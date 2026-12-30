//! Based on danser-go's movers and their default settings, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go
//!
//! It credits TechnoJo4's osu! fork for the momentum mover.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::Vec2;

use super::path::{Curve, PIXELS_PER_CELL, Shape, Waypoint};

/// The angle that one point is at from another.
fn angle(of: Vec2, from: Vec2) -> f32 {
    (of - from).to_angle()
}

fn towards(angle: f32, distance: f32) -> Vec2 {
    Vec2::from_angle(angle) * distance
}

/// The same angle, from -PI to PI.
fn half_turn(angle: f32) -> f32 {
    let angle = angle.rem_euclid(TAU);
    if angle > PI { angle - TAU } else { angle }
}

/// The same curve with one control point as with two.
fn quadratic(from: Vec2, control: Vec2, to: Vec2) -> Shape {
    let [a, b] = [from, to].map(|end| end.lerp(control, 2.0 / 3.0));
    Shape::Cubic([from, a, b, to])
}

fn straight(from: Vec2, to: Vec2) -> Shape {
    quadratic(from, from.midpoint(to), to)
}

/// Makes a curve between each two notes in turn.
fn each(points: &[Waypoint], mut shape: impl FnMut(&Waypoint, &Waypoint) -> Shape) -> Vec<Curve> {
    let pairs = points.windows(2);
    pairs
        .map(|pair| Curve::between(&pair[0], &pair[1], shape(&pair[0], &pair[1])))
        .collect()
}

pub fn flower(points: &[Waypoint]) -> Vec<Curve> {
    const ANGLE: f32 = FRAC_PI_2;
    const REACH: f32 = 0.666;
    let mut last_angle = 0.0;
    let mut last_position = Vec2::ZERO;
    let mut side = 1.0;
    each(points, |from, to| {
        let (from, to) = (from.position, to.position);
        let shape = if from == to {
            straight(from, to)
        } else {
            let turn = (last_position - from).angle_to(to - from).abs();
            if last_position != from && turn >= ANGLE {
                side = -side;
            }
            let reach = from.distance(to) * REACH;
            let arriving = angle(from, to) - ANGLE * side;
            let leaving = last_angle + PI;
            last_angle = arriving;
            Shape::Cubic([
                from,
                from + towards(leaving, reach),
                to + towards(arriving, reach),
                to,
            ])
        };
        last_position = from;
        shape
    })
}

pub fn bezier(points: &[Waypoint]) -> Vec<Curve> {
    const AGGRESSIVENESS: f32 = 60.0;
    let mut control = Vec2::ZERO;
    let mut last_speed = None;
    each(points, |from, to| {
        let length_ms = (to.time_ms - from.time_ms) as f32;
        let (from, to) = (from.position, to.position);
        let distance = from.distance(to);
        let speed = last_speed.unwrap_or(distance / length_ms);
        last_speed = Some((distance + 1.0) / length_ms);
        if from == to {
            return straight(from, to);
        }
        control = from + towards(angle(from, control), speed * AGGRESSIVENESS);
        quadratic(from, control, to)
    })
}

pub fn momentum(points: &[Waypoint]) -> Vec<Curve> {
    const REACH: f32 = 0.45;
    const STREAM_REACH: f32 = 0.7;
    const SHARP_REACH: f32 = 0.6;
    /// How close to turning back counts as sharp.
    const SHARP: f32 = 40.0 / 180.0 * PI;
    let in_stream = |distance_squared| (25.0..=10_000.0).contains(&distance_squared);

    let mut last_control = None;
    let mut was_stream = false;
    let mut curves = Vec::new();
    for (i, pair) in points.windows(2).enumerate() {
        let (from, to) = (pair[0].position, pair[1].position);
        // Where it goes after this, once it goes anywhere.
        let mut later = points[i + 1..].windows(2);
        let next = later.find(|pair| pair[0].position != pair[1].position);
        let mut arriving = match next {
            Some(next) => angle(next[0].position, next[1].position),
            None => angle(last_control.unwrap_or_default(), from),
        };
        let leaving = match last_control {
            Some(control) => angle(from, control),
            None => arriving + PI,
        };

        let before = from.distance_squared(to);
        let after = points.get(i + 2);
        let after = after.map(|next| to.distance_squared(next.position));
        let stream = after.is_some_and(|after| in_stream(before) && was_stream || in_stream(after));
        was_stream = stream;

        let (forward, back) = (angle(to, from), angle(from, to));
        let mut reach = REACH;
        if stream && (arriving - forward).rem_euclid(TAU) < TAU - SHARP {
            let left = (leaving - back).rem_euclid(TAU) > PI;
            arriving = back + if left { -FRAC_PI_2 } else { FRAC_PI_2 };
            reach = STREAM_REACH;
        } else if half_turn(arriving - forward).abs() < SHARP {
            let left = (arriving - forward).rem_euclid(TAU) < FRAC_PI_2;
            arriving = forward + if left { -FRAC_PI_2 } else { FRAC_PI_2 };
            reach = SHARP_REACH;
        } else if let Some(after) = after {
            arriving = back + before / (before + after) * half_turn(arriving - back);
        }
        let length_ms = (pair[1].time_ms - pair[0].time_ms) as f32;
        if length_ms >= 500.0 {
            reach *= 2.0 * length_ms / 500.0;
        }

        let shape = if from == to {
            straight(from, to)
        } else {
            let reach = from.distance(to) * reach;
            let control = to + towards(arriving, reach);
            last_control = Some(control);
            Shape::Cubic([from, from + towards(leaving, reach), control, to])
        };
        curves.push(Curve::between(&pair[0], &pair[1], shape));
    }
    curves
}

pub fn circular(points: &[Waypoint]) -> Vec<Curve> {
    /// Slower than this, it keeps going around the same way.
    const STREAM_MS: f64 = 130.0;
    let mut clockwise = true;
    each(points, |from, to| {
        if to.time_ms - from.time_ms < STREAM_MS {
            clockwise = !clockwise;
        }
        let centre = from.position.midpoint(to.position);
        Shape::HalfCircle {
            centre,
            start: from.position - centre,
            clockwise,
        }
    })
}

pub fn aggressive(points: &[Waypoint]) -> Vec<Curve> {
    let mut last_angle = 0.0;
    each(points, |from, to| {
        let reach = (to.time_ms - from.time_ms) as f32;
        let control = from.position + towards(last_angle + PI, reach);
        if reach > 1.0 {
            last_angle = angle(control, to.position);
        }
        quadratic(from.position, control, to.position)
    })
}

pub fn axis(points: &[Waypoint]) -> Vec<Curve> {
    each(points, |from, to| Shape::Corner {
        from: from.position,
        to: to.position,
    })
}

pub fn pippi(points: &[Waypoint]) -> Vec<Curve> {
    each(points, |from, to| Shape::Orbit {
        from: from.position,
        to: to.position,
        // Just inside of a note.
        radii: [from, to].map(|point| {
            if point.shared {
                0.0
            } else {
                PIXELS_PER_CELL * 0.4
            }
        }),
        turns_per_ms: 1.6 / 1000.0,
    })
}

pub fn exgon(points: &[Waypoint]) -> Vec<Curve> {
    each(points, |from, to| Shape::Flicker {
        from: from.position,
        to: to.position,
        every_ms: 50.0,
    })
}

pub fn linear(points: &[Waypoint]) -> Vec<Curve> {
    each(points, |from, to| Shape::Line {
        from: from.position,
        to: to.position,
    })
}
