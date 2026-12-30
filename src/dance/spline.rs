//! Based on danser-go's spline mover and B-spline solver, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go

use std::f32::consts::{FRAC_PI_2, PI};

use glam::Vec2;

use super::path::{Curve, Shape, Waypoint};

/// Notes are a stream while the squares of the distances between them are
/// within this. It gets easier to stay one than to become one.
const STREAM_MIN: f32 = 25.0;
const STREAM_ENTRY_MAX: f32 = 4000.0;
const STREAM_EXIT_MAX: f32 = 8000.0;

/// One curve through every note, with half circles between those in streams.
pub fn spline(points: &[Waypoint]) -> Vec<Curve> {
    let mut path = vec![points[0]];
    let mut stream = false;
    let mut angle = 0.0f32;
    for (i, point) in points.iter().enumerate().skip(1) {
        if i > 1
            && let Some(next) = points.get(i + 1)
        {
            let previous = &points[i - 1];
            let max = if stream {
                STREAM_EXIT_MAX
            } else {
                STREAM_ENTRY_MAX
            };
            let before = previous.position.distance_squared(point.position);
            let after = point.position.distance_squared(next.position);
            let in_range = STREAM_MIN..=max;
            if !(in_range.contains(&before) && in_range.contains(&after)) {
                stream = false;
                angle = 0.0;
            } else if !stream {
                stream = true;
            } else if angle != 0.0 {
                // Each is on the other side from the last.
                angle = -angle;
            } else {
                // Start on the outside of the turn.
                let last = path[path.len() - 1].position;
                let turn = (point.position - last).perp_dot(next.position - last);
                angle = if turn > 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 };
            }

            if angle != 0.0 {
                let middle = previous.position.midpoint(point.position);
                let radius = middle - previous.position;
                for step in -2..=2 {
                    let step = step as f32;
                    let turn = angle - (step * PI / 6.0).copysign(step * angle);
                    path.push(Waypoint {
                        time_ms: previous.time_ms
                            + (point.time_ms - previous.time_ms) * f64::from(3.0 + step) / 6.0,
                        position: middle + Vec2::from_angle(turn).rotate(radius),
                        shared: false,
                    });
                }
            }
        }
        path.push(*point);
    }

    let positions: Vec<_> = path.iter().map(|point| point.position).collect();
    let tangents = tangents(&positions);
    let curves = path.windows(2).zip(tangents.windows(2));
    curves
        .map(|(ends, tangents)| {
            let (from, to) = (&ends[0], &ends[1]);
            let shape = Shape::Cubic([
                from.position,
                from.position + tangents[0],
                to.position - tangents[1],
                to.position,
            ]);
            Curve::between(from, to, shape)
        })
        .collect()
}

/// Finds the tangent at each point that makes the curve through them the
/// smoothest. There must be at least two.
fn tangents(points: &[Vec2]) -> Vec<Vec2> {
    let last = points.len() - 1;
    let mut tangents = vec![Vec2::ZERO; points.len()];
    tangents[0] = (points[1] - points[0]) / 3.0;
    tangents[last] = (points[last] - points[last - 1]) / 3.0;

    // Each depends on both of its neighbours. Going forwards gets rid of the
    // one before, then going backwards fills in the one after.
    let mut factors = vec![0.0; points.len()];
    for i in 1..last {
        factors[i] = -1.0 / (4.0 + factors[i - 1]);
        let around = points[i + 1] - points[i - 1];
        tangents[i] = (around - tangents[i - 1]) * -factors[i];
    }
    for i in (1..last).rev() {
        tangents[i] = tangents[i] + tangents[i + 1] * factors[i];
    }
    tangents
}
