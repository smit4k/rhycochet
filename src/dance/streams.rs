//! Makes dances smooth in streams, which Rhythia's grid would otherwise make
//! them stutter and sway in. The cursor only has to hit the notes, not go
//! through their middle.

use super::path::{Curve, PAUSE_MS, PIXELS_PER_CELL, Shape, Waypoint};
use super::spline::TANGENT_REACH;

/// Notes are a stream while they are at most this far apart, which includes
/// cells that touch at a corner.
pub const STREAM_MS: f64 = 130.0;
const STREAM_DISTANCE: f32 = 1.5 * PIXELS_PER_CELL;

/// How far from the middle of a note in a stream the cursor can go through it.
const DRIFT: f32 = 0.25 * PIXELS_PER_CELL;

/// How far the cursor would be from the middle of repeated notes when it hits
/// them in passing, if it went straight and at an even speed.
const REPEAT_REACH: f32 = 0.35 * PIXELS_PER_CELL;
/// It can be about this much faster than that.
const REPEAT_SPEED: f32 = 1.6;

/// The furthest from the middle of a note that it can be hit, which leaves a
/// little of the 0.57 cells that there are to spare.
const ROOM: f32 = 0.55 * PIXELS_PER_CELL;

/// Plans a dance that doesn't have to go through the middle of notes, but
/// still hits them all. Going around a grid is only made round for those that
/// don't depend on the angles between notes to look right.
pub fn smooth(
    points: &[Waypoint],
    round: bool,
    mover: fn(&[Waypoint]) -> Vec<Curve>,
) -> Vec<Curve> {
    // Those that would be missed if the cursor went as fast as the dance wants,
    // or if it didn't go through their middle.
    let mut slow = vec![false; points.len()];
    let mut exact = slow.clone();
    loop {
        let (mut path, half_lengths) = join_repeats(points, &exact);
        if round {
            round_streams(&mut path, &half_lengths, |time_ms| {
                let i = points.partition_point(|point| point.time_ms < time_ms);
                exact.get(i) == Some(&true)
            });
        }
        let mut curves = mover(&path);
        let curve_at = |curves: &[Curve], point: &Waypoint| {
            curves.partition_point(|curve| curve.end_ms < point.time_ms)
        };
        for (point, _) in points.iter().zip(&slow).filter(|(_, slow)| **slow) {
            let i = curve_at(&curves, point);
            slow_down(&mut curves[i]);
        }

        let mut missed = false;
        for (i, point) in points.iter().enumerate() {
            let position = curves[curve_at(&curves, point)].position(point.time_ms);
            let missed_by = (position - point.position).abs().max_element();
            if missed_by > ROOM && !exact[i] {
                exact[i] = slow[i];
                slow[i] = true;
                missed = true;
            }
        }
        if !missed {
            return curves;
        }
    }
}

/// Makes the cursor go no faster than it has to at the ends of a curve, while
/// still going the same way.
fn slow_down(curve: &mut Curve) {
    if let Shape::Cubic([from, leaving, arriving, to]) = &mut curve.shape {
        let limit = from.distance(*to) * TANGENT_REACH;
        *leaving = *from + (*leaving - *from).clamp_length_max(limit);
        *arriving = *to + (*arriving - *to).clamp_length_max(limit);
    }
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
fn join_repeats(points: &[Waypoint], exact: &[bool]) -> (Vec<Waypoint>, Vec<f64>) {
    let same = |a: &Waypoint, b: &Waypoint| a.position == b.position && !a.shared && !b.shared;
    let mut start = 0;
    let mut groups: Vec<_> = points
        .chunk_by(same)
        .map(|points| {
            let exact = &exact[start..start + points.len()];
            start += points.len();
            Repeats {
                points,
                joined: points.len() > 1 && !exact.contains(&true),
            }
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
fn round_streams(path: &mut [Waypoint], half_lengths: &[f64], is_exact: impl Fn(f64) -> bool) {
    let in_stream = |pair: &[Waypoint]| {
        let distance = pair[0].position.distance(pair[1].position);
        pair[1].time_ms - pair[0].time_ms <= STREAM_MS
            && distance > 0.0
            && distance <= STREAM_DISTANCE
    };
    let original = path.to_vec();
    for i in 1..path.len() - 1 {
        let around = original[i - 1..=i + 1].windows(2);
        if path[i].shared || is_exact(path[i].time_ms) || !{ around }.all(in_stream) {
            continue;
        }
        let [b, c, d] = [i - 1, i, i + 1].map(|i| original[i].position);
        // Past the end of the stream, it might as well go straight on.
        let further = |pair: Option<&[Waypoint]>, other: usize| {
            let pair = pair.filter(|pair| in_stream(pair));
            pair.map(|pair| pair[other].position)
        };
        let before = i.checked_sub(2).map(|start| &original[start..i]);
        let a = further(before, 0).unwrap_or(b * 2.0 - c);
        let e = further(original.get(i + 1..i + 3), 1).unwrap_or(d * 2.0 - c);
        // This gets rid of what alternates between points, and leaves alone
        // what is already a smooth curve.
        let sway = (a - b * 4.0 + c * 6.0 - d * 4.0 + e) / 16.0;
        // Repeated notes are already hit away from their middle.
        let reach = |other: usize| {
            let length_ms = (original[other].time_ms - original[i].time_ms).abs();
            c.distance(original[other].position) * (half_lengths[i] / length_ms) as f32
        };
        let room = ROOM - reach(i - 1).max(reach(i + 1)) * REPEAT_SPEED;
        path[i].position -= sway.clamp_length_max(room.clamp(0.0, DRIFT));
    }
}
