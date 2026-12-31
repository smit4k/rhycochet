//! What movers make: a path of curves, each arriving at a note on time.
//!
//! Bouncing off the borders is based on danser-go, copyright (c) 2018-2026
//! Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go

use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{FloatExt, Vec2};

use super::{CURSOR_BOUNDS, Mover, START_MS};
use crate::map::Note;

/// Movers work in osu! pixels, like what they are based on, for its numbers
/// to mean the same. Both playfields are as high as each other with this.
pub const PIXELS_PER_CELL: f32 = 128.0;

/// Notes this close in time are hit together, if they are close enough.
const TOGETHER_MS: u32 = 3;
const TOGETHER_DISTANCE: f32 = 1.0;

/// Anything longer than this between notes is a pause, which is filled with
/// bouncing off the borders.
pub const PAUSE_MS: f64 = 600.0;
/// In pixels per millisecond.
const PAUSE_SPEED: f32 = 1.1;

/// Somewhere to be at a certain time, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Waypoint {
    pub time_ms: f64,
    pub position: Vec2,
    /// Whether it is for notes in different places, which leaves less room.
    pub shared: bool,
}

/// Where to go for the notes, starting and ending in the middle. There are at
/// least two, all at different times.
pub fn waypoints(notes: &[Note], end_ms: f64) -> Vec<Waypoint> {
    let middle = |time_ms| Waypoint {
        time_ms,
        position: Vec2::ZERO,
        shared: false,
    };
    let mut points = vec![middle(START_MS)];
    let mut notes = notes.iter().peekable();
    while let Some(first) = notes.next() {
        let (mut min, mut max) = (first.position, first.position);
        while let Some(note) = notes.next_if(|note| {
            let size = max.max(note.position) - min.min(note.position);
            note.time_ms == first.time_ms
                || note.time_ms - first.time_ms <= TOGETHER_MS
                    && size.max_element() <= TOGETHER_DISTANCE
        }) {
            min = min.min(note.position);
            max = max.max(note.position);
        }
        // Aiming for the middle of the notes' bounding box minimises the
        // distance to the furthest, so if one position can hit them all, this
        // does.
        points.push(Waypoint {
            time_ms: f64::from(first.time_ms),
            position: to_pixels(min.midpoint(max)),
            shared: min != max,
        });
    }
    let last_ms = points[points.len() - 1].time_ms;
    if points.len() == 1 || end_ms - last_ms > PAUSE_MS {
        points.push(middle(end_ms.max(last_ms + 1.0)));
    }
    points
}

/// When there is nothing to play for a while.
pub fn pauses(points: &[Waypoint]) -> Vec<[f64; 2]> {
    let times = points.windows(2).map(|p| [p[0].time_ms, p[1].time_ms]);
    times
        .filter(|[start, end]| end - start > PAUSE_MS)
        .collect()
}

pub struct Curve {
    pub start_ms: f64,
    pub end_ms: f64,
    pub shape: Shape,
}

/// What a curve does, in pixels.
#[derive(Clone, Copy)]
pub enum Shape {
    /// A cubic Bézier curve.
    Cubic([Vec2; 4]),
    HalfCircle {
        centre: Vec2,
        /// From the centre to the start.
        start: Vec2,
        clockwise: bool,
    },
    /// Slows down towards the end.
    Line { from: Vec2, to: Vec2 },
    /// Goes sideways first, and slows down towards the end.
    Corner { from: Vec2, to: Vec2 },
    /// Circles around the way from one place to another.
    Orbit {
        from: Vec2,
        to: Vec2,
        /// At the start and end.
        radii: [f32; 2],
        turns_per_ms: f64,
    },
    /// Jumps somewhere else over and over.
    Flicker { from: Vec2, to: Vec2, every_ms: f64 },
}

impl Shape {
    /// The control points of a cubic Bézier curve that is nearly the same, or of
    /// a straight line for those that aren't smooth.
    pub fn points(self) -> [Vec2; 4] {
        match self {
            Self::Cubic(points) => points,
            Self::HalfCircle {
                centre,
                start,
                clockwise,
            } => {
                let side = if clockwise { 1.0 } else { -1.0 };
                let out = start.perp() * side * 4.0 / 3.0;
                let (from, to) = (centre + start, centre - start);
                [from, from + out, to + out, to]
            }
            Self::Line { from, to }
            | Self::Corner { from, to }
            | Self::Orbit { from, to, .. }
            | Self::Flicker { from, to, .. } => {
                [from, from.lerp(to, 1.0 / 3.0), from.lerp(to, 2.0 / 3.0), to]
            }
        }
    }
}

impl Curve {
    pub fn between(from: &Waypoint, to: &Waypoint, shape: Shape) -> Self {
        Self {
            start_ms: from.time_ms,
            end_ms: to.time_ms,
            shape,
        }
    }

    /// Where it is, in pixels.
    pub fn position(&self, time_ms: f64) -> Vec2 {
        let length_ms = self.end_ms - self.start_ms;
        let elapsed_ms = (time_ms - self.start_ms).clamp(0.0, length_ms);
        let t = (elapsed_ms / length_ms) as f32;
        match self.shape {
            Shape::Cubic([a, b, c, d]) => {
                let left = 1.0 - t;
                a * left * left * left
                    + b * 3.0 * left * left * t
                    + c * 3.0 * left * t * t
                    + d * t * t * t
            }
            Shape::HalfCircle {
                centre,
                start,
                clockwise,
            } => {
                let turn = if clockwise { t } else { -t };
                centre + Vec2::from_angle(turn * TAU / 2.0).rotate(start)
            }
            Shape::Line { from, to } => from.lerp(to, slow_down(t)),
            Shape::Corner { from, to } => {
                let sideways = (to.x - from.x).abs();
                let distance = sideways + (to.y - from.y).abs();
                let travelled = (t * FRAC_PI_2).sin() * distance;
                let corner = Vec2::new(to.x, from.y);
                if travelled < sideways {
                    from.move_towards(corner, travelled)
                } else {
                    corner.move_towards(to, travelled - sideways)
                }
            }
            Shape::Orbit {
                from,
                to,
                radii: [start, end],
                turns_per_ms,
            } => {
                let t = slow_down(t);
                let time_ms = self.start_ms + f64::from(t) * length_ms;
                let turn = (time_ms * turns_per_ms).rem_euclid(1.0) as f32;
                from.lerp(to, t) + Vec2::from_angle(turn * TAU) * start.lerp(end, t)
            }
            Shape::Flicker { from, to, every_ms } => {
                if elapsed_ms < every_ms {
                    from
                } else if length_ms - elapsed_ms < every_ms {
                    to
                } else {
                    let jump = (time_ms / every_ms).floor();
                    let random = Vec2::new(random(jump), random(jump + 0.5));
                    to_pixels((random * 2.0 - 1.0) * CURSOR_BOUNDS)
                }
            }
        }
    }

    /// Fills the time by bouncing off the borders. The original flies off and
    /// comes back, but on a grid that is often along the same line.
    fn pause(&mut self) {
        if matches!(self.shape, Shape::Orbit { .. } | Shape::Flicker { .. }) {
            return;
        }
        let length_ms = self.end_ms - self.start_ms;
        let at = |t: f64| self.position(self.start_ms + t * length_ms);
        let [start, end] = [at(0.0), at(1.0)];
        let leaving = (at(0.01) - start).normalize_or(Vec2::new(0.8, 0.6));
        let arriving = (end - at(0.99)).normalize_or(leaving);

        // Diagonal, so that it goes all over the grid.
        let heading = if leaving.x.abs() > leaving.y.abs() {
            Vec2::new(0.79, 0.61)
        } else {
            Vec2::new(0.61, 0.79)
        };
        let distance = length_ms as f32 * PAUSE_SPEED;
        let target = start + heading.copysign(leaving) * distance;
        let (x, side_x) = reflection(end.x, target.x);
        let (y, side_y) = reflection(end.y, target.y);
        let end = Vec2::new(x, y);
        let arriving = arriving * Vec2::new(side_x, side_y);
        let reach = distance / 3.0;
        self.shape = Shape::Cubic([start, start + leaving * reach, end - arriving * reach, end]);
    }
}

fn slow_down(t: f32) -> f32 {
    t * (2.0 - t)
}

/// From 0 to 1, more often near either than in between. Always the same for
/// the same seed.
fn random(seed: f64) -> f32 {
    let t = ((seed * 12.9898).sin() * 43758.5453).rem_euclid(1.0) as f32;
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - 4.0 * (1.0 - t).powi(3)
    }
}

/// Curves one after the other, which can go outside the grid as they bounce
/// off its borders.
pub struct Path {
    curves: Vec<Curve>,
}

impl Path {
    /// `pauses` are those in the whole map, as others can be playing the notes
    /// in between those that this is for.
    pub fn new(mut curves: Vec<Curve>, pauses: &[[f64; 2]]) -> Self {
        for curve in &mut curves {
            let is_pause = |&[start, end]: &[f64; 2]| start < curve.end_ms && end > curve.start_ms;
            if curve.end_ms - curve.start_ms > PAUSE_MS && pauses.iter().any(is_pause) {
                curve.pause();
            }
        }
        Self { curves }
    }
}

impl Mover for Path {
    /// Waits at the start before it is time to move, and at the end after.
    fn position(&self, time_ms: f64) -> Vec2 {
        let next = self.curves.partition_point(|c| c.end_ms <= time_ms);
        let curve = self.curves.get(next).or(self.curves.last());
        curve.map_or(Vec2::ZERO, |curve| from_pixels(curve.position(time_ms)))
    }
}

/// How far from the middle the cursor starts to turn away from the border,
/// which rounds off its bounces.
const TURN_START: f32 = 1.2;
/// How much further it would go in the time that it takes to turn back.
const TURN_LENGTH: f32 = (CURSOR_BOUNDS.x - TURN_START) * 2.0;

/// Reflects a coordinate off the borders.
fn bounce(x: f32) -> f32 {
    let turn = TURN_START + TURN_LENGTH;
    // There and back takes 4 of these, so it is mirrored around each turn.
    let x = (x + turn).rem_euclid(4.0 * turn) - turn;
    let x = if x > turn { 2.0 * turn - x } else { x };
    let past = x.abs() - TURN_START;
    if past > 0.0 {
        (x.abs() - past * past / (2.0 * TURN_LENGTH)).copysign(x)
    } else {
        x
    }
}

/// Finds what bounces to the same place as `x` and is the closest to `target`,
/// all in pixels, and -1 if it would be going the other way.
fn reflection(x: f32, target: f32) -> (f32, f32) {
    let turn = (TURN_START + TURN_LENGTH) * PIXELS_PER_CELL;
    let nearest = |x: f32| x + ((target - x) / (4.0 * turn)).round() * 4.0 * turn;
    let (same, mirrored) = (nearest(x), nearest(2.0 * turn - x));
    if (same - target).abs() <= (mirrored - target).abs() {
        (same, 1.0)
    } else {
        (mirrored, -1.0)
    }
}

/// Finds what bounces to a coordinate, or as near as it gets.
fn unbounce(x: f32) -> f32 {
    let past = x.abs().min(CURSOR_BOUNDS.x) - TURN_START;
    if past > 0.0 {
        let left = (1.0 - 2.0 * past / TURN_LENGTH).max(0.0).sqrt();
        (TURN_START + TURN_LENGTH * (1.0 - left)).copysign(x)
    } else {
        x
    }
}

/// Up is negative in pixels.
fn to_pixels(position: Vec2) -> Vec2 {
    Vec2::new(unbounce(position.x), -unbounce(position.y)) * PIXELS_PER_CELL
}

fn from_pixels(pixels: Vec2) -> Vec2 {
    let position = pixels / PIXELS_PER_CELL;
    Vec2::new(bounce(position.x), -bounce(position.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounces_are_smooth_and_can_be_undone() {
        let limit = CURSOR_BOUNDS.x;
        for i in -100..=100 {
            let x = i as f32 / 100.0 * limit;
            assert!((bounce(unbounce(x)) - x).abs() < 1e-3, "{x}");
        }
        assert!((bounce(unbounce(9.0)) - limit).abs() < 1e-4);

        // Going to a reflection ends up in the same place.
        for target in [-3000.0, -400.0, 0.0, 150.0, 5000.0] {
            let (x, _) = reflection(70.0, target);
            assert!((x - target).abs() <= 2.0 * limit * PIXELS_PER_CELL);
            let [there, here] = [x, 70.0].map(|x| bounce(x / PIXELS_PER_CELL));
            assert!((there - here).abs() < 1e-3);
        }

        const STEP: f32 = 0.01;
        let speed = |x| (bounce(x + STEP) - bounce(x)) / STEP;
        for i in -2000..2000 {
            let x = i as f32 * STEP;
            assert!(bounce(x).abs() <= limit + 1e-4);
            assert!((speed(x + STEP) - speed(x)).abs() < 0.05, "{x}");
        }
    }

    #[test]
    fn simultaneous_notes_share_a_waypoint_between_them() {
        let note = |time_ms, x, y| Note {
            time_ms,
            position: Vec2::new(x, y),
        };
        let notes = [
            note(100, 0.0, 0.0),
            note(200, -1.0, 0.0),
            note(200, 1.0, 1.0),
            note(300, 0.0, 0.0),
            note(302, 0.0, 1.0),
            note(400, -1.0, 0.0),
            note(402, 1.0, 0.0),
        ];
        let points: Vec<_> = waypoints(&notes, 402.0)
            .iter()
            .map(|point| (point.time_ms, from_pixels(point.position)))
            .collect();
        let expected = [
            (START_MS, 0.0, 0.0),
            (100.0, 0.0, 0.0),
            (200.0, 0.0, 0.5),
            (300.0, 0.0, 0.5),
            (400.0, -1.0, 0.0),
            (402.0, 1.0, 0.0),
        ];
        assert_eq!(points, expected.map(|(t, x, y)| (t, Vec2::new(x, y))));
    }
}
