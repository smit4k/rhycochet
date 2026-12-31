//! Based on danser-go's movers and their default settings, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go
//!
//! It credits TechnoJo4's osu! fork for the momentum mover.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::Vec2;

use super::path::{Curve, PIXELS_PER_CELL, Shape, Waypoint};
use super::spline;
use super::streams::STREAM_MS;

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

/// Notes in a stream that are at most this far apart are too close together for
/// a dance to do anything between them that doesn't look like a zigzag.
const CLOSE: f32 = 0.75 * PIXELS_PER_CELL;

/// Finds the tangents at the ends of each curve that is in a close stream,
/// for one smooth curve through all of it.
fn close_streams(points: &[Waypoint]) -> Vec<Option<[Vec2; 2]>> {
    let is_close = |from: &Waypoint, to: &Waypoint| {
        let distance = from.position.distance(to.position);
        to.time_ms - from.time_ms <= STREAM_MS && distance > 0.0 && distance <= CLOSE
    };
    let mut found = Vec::with_capacity(points.len() - 1);
    for stream in points.chunk_by(is_close) {
        if stream.len() < 3 {
            found.resize(found.len() + stream.len(), None);
            continue;
        }
        let positions: Vec<_> = stream.iter().map(|point| point.position).collect();
        // The way that it would turn at the ends if it kept on turning.
        let end = |a: Vec2, b: Vec2, c: Vec2| {
            let tangent = (b * 4.0 - a * 3.0 - c) / 6.0;
            tangent.clamp_length_max(a.distance(b) * spline::TANGENT_REACH)
        };
        let last = positions.len() - 1;
        let leaving = end(positions[0], positions[1], positions[2]);
        let arriving = -end(positions[last], positions[last - 1], positions[last - 2]);
        let tangents = spline::tangents(&positions, leaving, arriving);
        found.extend(tangents.windows(2).map(|ends| Some([ends[0], ends[1]])));
        found.push(None);
    }
    found.truncate(points.len() - 1);
    found
}

/// Makes a curve between each two notes in turn, except in close streams. It
/// is given which that is, and the last control point before it, which is the
/// way that the cursor comes from.
fn flowing(
    points: &[Waypoint],
    mut shape: impl FnMut(usize, Vec2, Vec2, Option<Vec2>) -> Shape,
) -> Vec<Curve> {
    let streams = close_streams(points);
    let mut last_control = None;
    let curves = points.windows(2).enumerate().map(|(i, pair)| {
        let (from, to) = (pair[0].position, pair[1].position);
        let shape = if let Some([leaving, arriving]) = streams[i] {
            Shape::Cubic([from, from + leaving, to - arriving, to])
        } else {
            let shape = shape(i, from, to, last_control);
            let before = i.checked_sub(1).and_then(|i| streams[i]);
            let after = streams.get(i + 1).copied().flatten();
            if from != to && (before.is_some() || after.is_some()) {
                // Carry on from the stream before, and into the one after.
                let [_, mut leaving, mut arriving, _] = shape.points();
                if let Some([_, tangent]) = before {
                    leaving = from + tangent.normalize_or_zero() * from.distance(leaving);
                }
                if let Some([tangent, _]) = after {
                    arriving = to - tangent.normalize_or_zero() * to.distance(arriving);
                }
                Shape::Cubic([from, leaving, arriving, to])
            } else {
                shape
            }
        };
        let control = shape.points()[2];
        if control != to {
            last_control = Some(control);
        }
        Curve::between(&pair[0], &pair[1], shape)
    });
    curves.collect()
}

pub fn flower(points: &[Waypoint]) -> Vec<Curve> {
    const ANGLE: f32 = FRAC_PI_2;
    const REACH: f32 = 0.666;
    let mut side = 1.0;
    flowing(points, |i, from, to, last_control| {
        if from == to {
            return straight(from, to);
        }
        let last = points[i.saturating_sub(1)].position;
        let turn = (last - from).angle_to(to - from).abs();
        if last != from && turn >= ANGLE {
            side = -side;
        }
        let reach = from.distance(to) * REACH;
        let arriving = angle(from, to) - ANGLE * side;
        let leaving = last_control.map_or(PI, |control| angle(from, control));
        Shape::Cubic([
            from,
            from + towards(leaving, reach),
            to + towards(arriving, reach),
            to,
        ])
    })
}

pub fn bezier(points: &[Waypoint]) -> Vec<Curve> {
    const AGGRESSIVENESS: f32 = 60.0;
    let measure = |i: usize| {
        let (from, to) = (&points[i], &points[i + 1]);
        let distance = from.position.distance(to.position);
        (distance, (to.time_ms - from.time_ms) as f32)
    };
    flowing(points, |i, from, to, last_control| {
        if from == to {
            return straight(from, to);
        }
        let speed = if i == 0 {
            let (distance, length_ms) = measure(i);
            distance / length_ms
        } else {
            let (distance, length_ms) = measure(i - 1);
            (distance + 1.0) / length_ms
        };
        let leaving = angle(from, last_control.unwrap_or_default());
        quadratic(from, from + towards(leaving, speed * AGGRESSIVENESS), to)
    })
}

pub fn momentum(points: &[Waypoint]) -> Vec<Curve> {
    const REACH: f32 = 0.45;
    const STREAM_REACH: f32 = 0.7;
    const SHARP_REACH: f32 = 0.6;
    /// How close to turning back counts as sharp.
    const SHARP: f32 = 40.0 / 180.0 * PI;
    let in_stream = |distance_squared| (25.0..=10_000.0).contains(&distance_squared);

    let mut was_stream = false;
    flowing(points, |i, from, to, last_control| {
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
        let length_ms = (points[i + 1].time_ms - points[i].time_ms) as f32;
        if length_ms >= 500.0 {
            reach *= 2.0 * length_ms / 500.0;
        }

        if from == to {
            return straight(from, to);
        }
        let reach = from.distance(to) * reach;
        Shape::Cubic([
            from,
            from + towards(leaving, reach),
            to + towards(arriving, reach),
            to,
        ])
    })
}

pub fn circular(points: &[Waypoint]) -> Vec<Curve> {
    let mut clockwise = true;
    flowing(points, |i, from, to, _| {
        // In slower parts, it keeps going around the same way.
        if points[i + 1].time_ms - points[i].time_ms < STREAM_MS {
            clockwise = !clockwise;
        }
        let centre = from.midpoint(to);
        Shape::HalfCircle {
            centre,
            start: from - centre,
            clockwise,
        }
    })
}

pub fn aggressive(points: &[Waypoint]) -> Vec<Curve> {
    flowing(points, |i, from, to, last_control| {
        let reach = (points[i + 1].time_ms - points[i].time_ms) as f32;
        let leaving = last_control.map_or(PI, |control| angle(from, control));
        quadratic(from, from + towards(leaving, reach), to)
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
