//! Based on danser-go's spline mover and B-spline solver, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go

use glam::Vec2;

use super::path::{Curve, Shape, Waypoint};

/// The longest that a tangent can be, compared to the distance to the closest
/// note on either side. It is a third at an even speed.
pub const TANGENT_REACH: f32 = 0.4;

/// One curve through every note. The original adds half circles between those
/// in streams, but Rhythia's can be so close together that they look like a
/// zigzag.
pub fn spline(points: &[Waypoint]) -> Vec<Curve> {
    let positions: Vec<_> = points.iter().map(|point| point.position).collect();
    let last = points.len() - 1;
    let first_tangent = (positions[1] - positions[0]) / 3.0;
    let last_tangent = (positions[last] - positions[last - 1]) / 3.0;
    let tangents = tangents(&positions, first_tangent, last_tangent);
    let curves = points.windows(2).zip(tangents.windows(2));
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
/// smoothest, without a jump throwing it far past the end of a stream. There
/// must be at least two.
pub fn tangents(points: &[Vec2], leaving: Vec2, arriving: Vec2) -> Vec<Vec2> {
    let last = points.len() - 1;
    let mut fixed = vec![None; points.len()];
    fixed[0] = Some(leaving);
    fixed[last] = Some(arriving);
    loop {
        let tangents = smoothest(points, &fixed);
        let mut changed = false;
        for i in 1..last {
            // It has to go somewhere between repeated notes.
            let distances = [i - 1, i + 1].map(|other| points[i].distance(points[other]));
            let closest = distances.into_iter().filter(|&distance| distance > 0.0);
            let limit = closest.fold(f32::INFINITY, f32::min) * TANGENT_REACH;
            if fixed[i].is_none() && tangents[i].length() > limit {
                fixed[i] = Some(tangents[i].clamp_length_max(limit));
                changed = true;
            }
        }
        if !changed {
            return tangents;
        }
    }
}

/// Finds the tangents that aren't fixed. The first and last must be.
fn smoothest(points: &[Vec2], fixed: &[Option<Vec2>]) -> Vec<Vec2> {
    // Each depends on both of its neighbours. Going forwards gets rid of the
    // one before, then going backwards fills in the one after.
    let mut tangents = vec![Vec2::ZERO; points.len()];
    let mut factors = vec![0.0; points.len()];
    for i in 0..points.len() {
        if let Some(tangent) = fixed[i] {
            tangents[i] = tangent;
            continue;
        }
        factors[i] = -1.0 / (4.0 + factors[i - 1]);
        let around = points[i + 1] - points[i - 1];
        tangents[i] = (around - tangents[i - 1]) * -factors[i];
    }
    for i in (0..points.len() - 1).rev() {
        tangents[i] = tangents[i] + tangents[i + 1] * factors[i];
    }
    tangents
}
