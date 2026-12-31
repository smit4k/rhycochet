//! How hard maps are. This gives the same star ratings as Rhythia, which treats
//! notes as circles in osu! and only looks at how hard they are to aim at. It
//! is based on these, which are both under the MIT license:
//! https://github.com/cunev/rhythia-web-utils
//! https://github.com/shlltz/Rhythia-Reimagined

use std::f64::consts::PI;

use glam::DVec2;

use crate::map::Note;

/// How far apart notes next to each other are in osu!.
const SPACING: f64 = 50.0;
/// Notes closer than this to the one before them are left out.
const NEAREST: f64 = 1.25;
/// A circle that Rhythia always has as well, and when it is.
const EXTRA: (DVec2, f64) = (DVec2::new(256.0, 192.0), 24_202.0);

/// How big circles are compared to the largest, and what distances are
/// multiplied by because of that.
const CIRCLE_SCALE: f64 = 0.71;
const DISTANCE_SCALE: f64 = 50.0 / (64.0 * CIRCLE_SCALE);
/// How far circles at the same time and place are moved.
const STACK_OFFSET: f64 = -6.4 * CIRCLE_SCALE;
const STACK_DISTANCE: f64 = 3.0;

const SHORTEST_MS: f64 = 25.0;
const SECTION_MS: f64 = 400.0;
/// How much strain is left after a second.
const STRAIN_LEFT: f64 = 0.15;
const STRAIN: f64 = 23.55;

struct Circle {
    position: DVec2,
    time_ms: f64,
}

/// Moving from one circle to the next.
#[derive(Clone, Copy)]
struct Jump {
    /// Never too short.
    ms: f64,
    distance: f64,
    /// Between it and the jump before, if there is one.
    angle: Option<f64>,
}

impl Jump {
    fn velocity(self) -> f64 {
        self.distance / self.ms
    }
}

/// The rating of a map. `notes` have to be in order.
pub fn rate(notes: &[Note]) -> f64 {
    let circles = circles(notes);
    let Some(last) = circles.last() else {
        return 0.0;
    };
    ratings_at(&circles, &[last.time_ms])[0]
}

/// The rating of only the part up to and including each note, starting with
/// none of them. The last is `whole`, which is the rating of the map.
pub fn live(notes: &[Note], whole: f64) -> Vec<f64> {
    let times: Vec<_> = notes.iter().map(|note| f64::from(note.time_ms)).collect();
    let ratings = ratings_at(&circles(notes), &times);
    // Ratings from the game could be from another version of it.
    let own = rate(notes);
    let scale = if own > 0.0 { whole / own } else { 0.0 };
    let mut live = vec![0.0];
    live.extend(ratings.iter().map(|rating| rating * scale));
    if let Some(last) = live.last_mut().filter(|_| !notes.is_empty()) {
        *last = whole;
    }
    live
}

fn circles(notes: &[Note]) -> Vec<Circle> {
    let mut kept: Vec<Circle> = Vec::new();
    let mut previous: Option<DVec2> = None;
    for note in notes {
        // From the top left of the grid.
        let position = note.position.as_dvec2();
        let position = DVec2::new(position.x + 1.0, 1.0 - position.y);
        if previous.is_some_and(|previous| previous.distance(position) < NEAREST) {
            continue;
        }
        previous = Some(position);
        kept.push(Circle {
            position: (position * SPACING + 0.5).floor(),
            time_ms: note.time_ms.into(),
        });
    }
    // Rhythia forgets about the last one.
    kept.pop();
    let (position, time_ms) = EXTRA;
    let place = kept.partition_point(|circle| circle.time_ms < time_ms);
    kept.insert(place, Circle { position, time_ms });
    stack(&mut kept);
    kept
}

/// Moves circles that would be hidden by others at the same time.
fn stack(circles: &mut [Circle]) {
    let mut heights = vec![0; circles.len()];
    for i in (1..circles.len()).rev() {
        if heights[i] != 0 {
            continue;
        }
        let mut top = i;
        for below in (0..i).rev() {
            if circles[below].time_ms < circles[top].time_ms {
                break;
            }
            if circles[below].position.distance(circles[top].position) < STACK_DISTANCE {
                heights[below] = heights[top] + 1;
                top = below;
            }
        }
    }
    for (circle, height) in circles.iter_mut().zip(heights) {
        circle.position += f64::from(height) * STACK_OFFSET;
    }
}

/// The rating of only the circles up to each of these times, which have to be in
/// order.
fn ratings_at(circles: &[Circle], times_ms: &[f64]) -> Vec<f64> {
    let jumps = jumps(circles);
    // The most strain there was in each section, and in the current one.
    let mut peaks: Vec<f64> = Vec::new();
    let mut peak: f64 = 0.0;
    let mut strain = 0.0;
    let mut section_end_ms = None;
    let mut next = 0;
    let mut rating = 0.0;
    let mut ratings = Vec::with_capacity(times_ms.len());
    for &until_ms in times_ms {
        let first = next;
        while let Some(circle) = circles.get(next + 1).filter(|c| c.time_ms <= until_ms) {
            let (time_ms, before_ms) = (circle.time_ms, circles[next].time_ms);
            let left = |ms: f64| STRAIN_LEFT.powf(ms / 1000.0);
            let end_ms = section_end_ms.get_or_insert((time_ms / SECTION_MS).ceil() * SECTION_MS);
            while time_ms > *end_ms {
                peaks.push(peak);
                peak = strain * left(*end_ms - before_ms);
                *end_ms += SECTION_MS;
            }
            strain = strain * left(time_ms - before_ms) + aim(&jumps[..=next]) * STRAIN;
            peak = peak.max(strain);
            next += 1;
        }
        if next != first {
            let current = peaks.iter().copied().chain([peak]);
            rating = rating_of(current.filter(|&peak| peak > 0.0).collect());
        }
        ratings.push(rating);
    }
    ratings
}

fn jumps(circles: &[Circle]) -> Vec<Jump> {
    let jump = |i: usize| {
        let (from, to) = (&circles[i - 1], &circles[i]);
        let angle = i.checked_sub(2).map(|i| {
            let back = circles[i].position - from.position;
            let on = to.position - from.position;
            back.perp_dot(on).atan2(back.dot(on)).abs()
        });
        Jump {
            ms: (to.time_ms - from.time_ms).max(SHORTEST_MS),
            distance: from.position.distance(to.position) * DISTANCE_SCALE,
            angle,
        }
    };
    (1..circles.len()).map(jump).collect()
}

/// How hard the last of these jumps is to aim.
fn aim(jumps: &[Jump]) -> f64 {
    let &[.., before_last, last, jump] = jumps else {
        return 0.0;
    };
    let (velocity, last_velocity) = (jump.velocity(), last.velocity());
    let (shorter_ms, longer_ms) = (jump.ms.min(last.ms), jump.ms.max(last.ms));
    let (mut wide, mut acute) = (0.0, 0.0);
    // Angles only matter if there is a steady rhythm.
    if longer_ms < 1.25 * shorter_ms
        && let (Some(angle), Some(last_angle), Some(angle_before)) =
            (jump.angle, last.angle, before_last.angle)
    {
        let bonus = velocity.min(last_velocity);
        wide = wideness(angle);
        if jump.ms <= 100.0 {
            acute = (1.0 - wide)
                * (1.0 - wideness(last_angle))
                * bonus.min(125.0 / jump.ms)
                * ease(((100.0 - jump.ms) / 25.0).min(1.0))
                * ease((jump.distance.clamp(50.0, 100.0) - 50.0) / 50.0);
        }
        wide *= bonus * (1.0 - wide.min(wideness(last_angle).powi(3)));
        acute *= 0.5 + 0.5 * (1.0 - acute.min((1.0 - wideness(angle_before)).powi(3)));
    }
    let mut change = 0.0;
    let fastest = velocity.max(last_velocity);
    if fastest > 0.0 {
        let difference = (last_velocity - velocity).abs();
        change = (125.0 / shorter_ms).min(difference)
            * ease(difference / fastest)
            * (shorter_ms / longer_ms).powi(2);
    }
    velocity + (acute * 1.95).max(wide * 1.5 + change * 0.75)
}

fn wideness(angle: f64) -> f64 {
    let angle = angle.clamp(PI / 6.0, PI * 5.0 / 6.0);
    (0.75 * (angle - PI / 6.0)).sin().powi(2)
}

fn ease(part: f64) -> f64 {
    (PI / 2.0 * part).sin().powi(2)
}

/// Harder sections count for more, but less so for the very hardest.
fn rating_of(mut peaks: Vec<f64>) -> f64 {
    const REDUCED: usize = 10;
    peaks.sort_by(|a, b| b.total_cmp(a));
    for (i, peak) in peaks.iter_mut().take(REDUCED).enumerate() {
        let part = (1.0 + 9.0 * i as f64 / REDUCED as f64).log10();
        *peak *= 0.75 + 0.25 * part;
    }
    peaks.sort_by(|a, b| b.total_cmp(a));
    let sum = peaks.iter().rev().fold(0.0, |sum, peak| sum * 0.9 + peak);

    // How osu! turns that into stars with Relax on, which ignores speed.
    let aim = (sum * 1.06).sqrt() * 0.9;
    let performance = |skill: f64| (5.0 * skill.max(1.0) - 4.0).powi(3) / 100_000.0;
    let both = performance(aim).powf(1.1) + performance(0.0).powf(1.1);
    let total = both.powf(1.0 / 1.1);
    1.14_f64.cbrt() * 0.027 * ((100_000.0 / 2_f64.powf(1.0 / 1.1) * total).cbrt() + 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jumps between corners, which get faster.
    fn notes() -> Vec<Note> {
        let corners = [
            (-1.0, 1.0),
            (1.0, -1.0),
            (1.0, 1.0),
            (-1.0, -1.0),
            (0.0, 1.0),
        ];
        let note = |i: usize| Note {
            time_ms: 1000 + 300 * i as u32 - (i * i) as u32 / 2,
            position: glam::Vec2::from(corners[i % corners.len()]),
        };
        (0..150).map(note).collect()
    }

    #[test]
    fn ratings_build_up_to_the_whole_map() {
        let notes = notes();
        let whole = rate(&notes);
        let live = live(&notes, whole);
        assert_eq!(live.len(), notes.len() + 1);
        assert_eq!((live[0], live[150]), (0.0, whole));
        assert!(live.is_sorted(), "{live:?}");
        assert!(live[75] < whole * 0.95);
    }

    #[test]
    fn small_movements_are_easy() {
        let mut near = notes();
        for note in &mut near {
            note.position *= 0.5;
        }
        assert!(rate(&near) < rate(&notes()) * 0.8);
        // There is always a circle, even without any notes.
        assert!(rate(&[]) < 0.2);
        assert_eq!(live(&[], 3.0), [0.0]);
    }
}
