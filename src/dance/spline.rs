//! Based on danser-go's spline mover and B-spline solver, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go

use glam::Vec2;

use super::path::{Curve, PAUSE_MS, PIXELS_PER_CELL, Shape, Waypoint};

/// How far the cursor would be from the middle of repeated notes when it hits
/// them in passing, if it went straight and at an even speed. With the limit
/// on tangents, it is always within the 0.57 cells that it has to be.
const REPEAT_REACH: f32 = 0.35 * PIXELS_PER_CELL;

/// The longest that a tangent can be, compared to the distance to the closest
/// note on either side. It is a third at an even speed.
const TANGENT_REACH: f32 = 0.4;

/// Notes are a stream while they are at most this far apart, which includes
/// cells that touch at a corner.
const STREAM_MS: f64 = 130.0;
const STREAM_DISTANCE: f32 = 1.5 * PIXELS_PER_CELL;

/// How far from the middle of a note in a stream the cursor can go through it.
const DRIFT: f32 = 0.25 * PIXELS_PER_CELL;

/// How far from their middle repeated notes in a stream can be hit, which leaves
/// a little of the 0.57 cells to spare. The cursor can be about this much faster
/// there than if it went at an even speed.
const REPEAT_ROOM: f32 = 0.55 * PIXELS_PER_CELL;
const REPEAT_SPEED: f32 = 1.6;

/// One curve through every note. The original adds half circles between those
/// in streams, but Rhythia's can be so close together that they look like a
/// zigzag.
pub fn spline(points: &[Waypoint]) -> Vec<Curve> {
    let (path, half_lengths) = join_repeats(points);
    let positions = round_streams(&path, &half_lengths);
    let tangents = tangents(&positions);
    (1..path.len())
        .map(|i| {
            let (from, to) = (positions[i - 1], positions[i]);
            let (leaving, arriving) = (from + tangents[i - 1], to - tangents[i]);
            let shape = Shape::Cubic([from, leaving, arriving, to]);
            Curve::between(&path[i - 1], &path[i], shape)
        })
        .collect()
}

/// Notes that are repeated in the same place.
struct Repeats<'a> {
    points: &'a [Waypoint],
    /// Whether to pass through once, halfway through them.
    joined: bool,
}

impl Repeats<'_> {
    /// When to arrive and leave.
    fn times(&self) -> [f64; 2] {
        let [start, end] = [self.points[0], self.points[self.points.len() - 1]].map(|p| p.time_ms);
        if self.joined {
            [start.midpoint(end); 2]
        } else {
            [start, end]
        }
    }

    /// Whether they can all be hit when passing through once.
    fn can_join(&self, before: &Self, after: &Self) -> bool {
        let [start, end] = [self.points[0], self.points[self.points.len() - 1]].map(|p| p.time_ms);
        let middle = start.midpoint(end);
        [(before, before.times()[1]), (after, after.times()[0])]
            .into_iter()
            .all(|(other, time_ms)| {
                let length_ms = (time_ms - middle).abs();
                let distance = self.points[0].position.distance(other.points[0].position);
                let reach = distance * ((middle - start) / length_ms) as f32;
                // Bouncing during a pause is faster than this expects.
                length_ms <= PAUSE_MS && reach <= REPEAT_REACH
            })
    }
}

/// Replaces repeated notes with one halfway through them where they can all be
/// hit in passing. Stopping for each makes a small loop. Also gives how long
/// before and after each point there are notes that it has to hit.
fn join_repeats(points: &[Waypoint]) -> (Vec<Waypoint>, Vec<f64>) {
    let same = |a: &Waypoint, b: &Waypoint| a.position == b.position && !a.shared && !b.shared;
    let mut groups: Vec<_> = points
        .chunk_by(same)
        .map(|points| Repeats {
            points,
            joined: points.len() > 1,
        })
        .collect();
    // The path has to start and end when it did.
    let last = groups.len() - 1;
    groups[0].joined = false;
    groups[last].joined = false;
    // Stopping for some leaves less time to get to those around them.
    let mut changed = true;
    while changed {
        changed = false;
        for i in (1..last).chain((1..last).rev()) {
            if groups[i].joined && !groups[i].can_join(&groups[i - 1], &groups[i + 1]) {
                groups[i].joined = false;
                changed = true;
            }
        }
    }

    let mut path = Vec::with_capacity(points.len());
    let mut half_lengths = Vec::with_capacity(points.len());
    for group in &groups {
        if group.joined {
            let time_ms = group.times()[0];
            half_lengths.push(time_ms - group.points[0].time_ms);
            path.push(Waypoint {
                time_ms,
                ..group.points[0]
            });
        } else {
            path.extend_from_slice(group.points);
            half_lengths.resize(path.len(), 0.0);
        }
    }
    (path, half_lengths)
}

/// Moves the points of streams a little, so that going around a grid is round
/// instead of swaying in and out between its corners and sides.
fn round_streams(path: &[Waypoint], half_lengths: &[f64]) -> Vec<Vec2> {
    let mut positions: Vec<_> = path.iter().map(|point| point.position).collect();
    let in_stream = |pair: &[Waypoint]| {
        let distance = pair[0].position.distance(pair[1].position);
        pair[1].time_ms - pair[0].time_ms <= STREAM_MS
            && distance > 0.0
            && distance <= STREAM_DISTANCE
    };
    for i in 1..path.len() - 1 {
        if path[i].shared || !path[i - 1..=i + 1].windows(2).all(in_stream) {
            continue;
        }
        let [b, c, d] = [i - 1, i, i + 1].map(|i| path[i].position);
        // Past the end of the stream, it might as well go straight on.
        let further = |pair: Option<&[Waypoint]>, other: usize| {
            let pair = pair.filter(|pair| in_stream(pair));
            pair.map(|pair| pair[other].position)
        };
        let before = i.checked_sub(2).map(|start| &path[start..i]);
        let a = further(before, 0).unwrap_or(b * 2.0 - c);
        let e = further(path.get(i + 1..i + 3), 1).unwrap_or(d * 2.0 - c);
        // This gets rid of what alternates between points, and leaves alone
        // what is already a smooth curve.
        let sway = (a - b * 4.0 + c * 6.0 - d * 4.0 + e) / 16.0;
        // Repeated notes are already hit away from their middle.
        let reach = |other: usize| {
            let length_ms = (path[other].time_ms - path[i].time_ms).abs();
            c.distance(path[other].position) * (half_lengths[i] / length_ms) as f32
        };
        let room = REPEAT_ROOM - reach(i - 1).max(reach(i + 1)) * REPEAT_SPEED;
        positions[i] -= sway.clamp_length_max(room.clamp(0.0, DRIFT));
    }
    positions
}

/// Finds the tangent at each point that makes the curve through them the
/// smoothest, without a jump throwing it far past the end of a stream. There
/// must be at least two.
fn tangents(points: &[Vec2]) -> Vec<Vec2> {
    let last = points.len() - 1;
    let mut fixed = vec![None; points.len()];
    fixed[0] = Some((points[1] - points[0]) / 3.0);
    fixed[last] = Some((points[last] - points[last - 1]) / 3.0);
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
