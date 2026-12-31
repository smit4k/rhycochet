//! Cursor movement. A mover plans its whole path when it is created, after
//! which the cursor position is a pure function of time.

mod movers;
mod path;
mod spline;
mod streams;

use clap::ValueEnum;
use glam::Vec2;

pub use path::{PIXELS_PER_CELL, Path};

use crate::map::Note;

/// How far the open-source client lets the cursor get from the centre on each axis: half
/// the 3-wide grid, less half the 0.2625-wide cursor.
pub const CURSOR_BOUNDS: Vec2 = Vec2::splat(1.5 - 0.2625 / 2.0);

/// When the cursor starts moving, which is as the song's lead-in does.
pub const START_MS: f64 = -1500.0;

pub trait Mover: Send + Sync {
    /// Where the cursor is, in the same coordinates as
    /// [`Note::position`].
    fn position(&self, time_ms: f64) -> Vec2;
}

/// The ways to get from note to note.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Style {
    /// One smooth curve through every note
    #[default]
    Spline,
    /// Wide loops, like petals
    Flower,
    /// Carries its direction through each note
    Momentum,
    /// Swings away from where it came from
    Bezier,
    /// Half circles
    Circular,
    /// Overshoots more the longer there is
    Aggressive,
    /// Sideways, then up or down
    Axis,
    /// Circles around within each note
    Pippi,
    /// Flickers all over the place
    Exgon,
    /// Straight lines
    Linear,
}

impl Style {
    /// `notes` must be sorted by time. The dance goes on until `end_ms`. There
    /// is a path for each of the cursors that share the notes.
    pub fn plan(self, notes: &[Note], end_ms: f64, cursors: usize) -> Vec<Path> {
        let pauses = path::pauses(&path::waypoints(notes, end_ms));
        let paths = (0..cursors).map(|i| {
            // They take turns.
            let notes: Vec<_> = notes.iter().skip(i).step_by(cursors).copied().collect();
            Path::new(self.curves(&path::waypoints(&notes, end_ms)), &pauses)
        });
        paths.collect()
    }

    fn curves(self, points: &[path::Waypoint]) -> Vec<path::Curve> {
        match self {
            Self::Spline => streams::smooth(points, true, spline::spline),
            Self::Flower => streams::smooth(points, false, movers::flower),
            Self::Momentum => streams::smooth(points, false, movers::momentum),
            Self::Bezier => streams::smooth(points, false, movers::bezier),
            Self::Circular => streams::smooth(points, false, movers::circular),
            Self::Aggressive => streams::smooth(points, false, movers::aggressive),
            Self::Axis => movers::axis(points),
            Self::Pippi => movers::pippi(points),
            Self::Exgon => movers::exgon(points),
            Self::Linear => movers::linear(points),
        }
    }
}

/// How the cursor and its trail look. All but the last glow.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Cursor {
    /// One colour, which slowly changes
    #[default]
    Solid,
    /// Leaves a rainbow behind
    Rainbow,
    /// Quickly goes through every colour
    Cycle,
    /// Fades from one colour to another
    Gradient,
    /// The game's own cursor and trail
    Rhythia,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub style: Style,
    pub cursor: Cursor,
    /// The radius, in osu! pixels. This and what follows don't affect the
    /// game's own cursor.
    pub size: f32,
    /// How long the trail is, compared to normal.
    pub length: f32,
    /// How many cursors take turns to play the notes.
    pub tag: usize,
    /// How many times everything is repeated in a circle.
    pub mirror: usize,
}

/// The most cursors that can take turns, and times that they can be repeated.
pub const MAX_CURSORS: usize = 8;

impl Default for Options {
    fn default() -> Self {
        Self {
            style: Style::default(),
            cursor: Cursor::default(),
            size: 12.0,
            length: 1.0,
            tag: 1,
            mirror: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{PI, TAU};

    use super::*;
    use crate::changes::{Changes, Mod};

    fn note(time_ms: u32, x: f32, y: f32) -> Note {
        Note {
            time_ms,
            position: Vec2::new(x, y),
        }
    }

    /// With one cursor.
    fn plan(style: Style, notes: &[Note], end_ms: f64) -> Path {
        style.plan(notes, end_ms, 1).remove(0)
    }

    /// Jumps, a stream, repeated and simultaneous notes, ones that are out of
    /// reach, and pauses.
    fn notes() -> Vec<Note> {
        let mut notes = Vec::new();
        for i in 0..200u32 {
            let cell = i * 7 % 9;
            let pause = i / 50 * 4000;
            let (x, y) = ((cell % 3) as f32 - 1.0, (cell / 3) as f32 - 1.0);
            notes.push(note(800 + pause + i * 130, x, y));
        }
        let end = notes.last().unwrap().time_ms;
        for i in 0..40 {
            let angle = i as f32 * 0.2;
            let position = Vec2::from_angle(angle) * 1.2;
            notes.push(note(end + 500 + i * 60, position.x, position.y));
        }
        let end = notes.last().unwrap().time_ms;
        for (after, x, y) in [
            (300, 0.0, 0.0),
            (450, 0.0, 0.0),
            (1500, 0.0, 0.0),
            (1600, -1.0, 1.0),
            (1600, 0.0, 1.0),
            (1602, 0.0, 0.0),
            (1800, 1.6, -5.0),
        ] {
            notes.push(note(end + after, x, y));
        }
        notes
    }

    #[test]
    fn every_style_hits_every_note_without_leaving_the_grid() {
        let notes = notes();
        let end_ms = f64::from(notes.last().unwrap().time_ms) + 5000.0;
        for &style in Style::value_variants() {
            let path = plan(style, &notes, end_ms);
            for note in &notes {
                let target = note.position.clamp(-CURSOR_BOUNDS, CURSOR_BOUNDS);
                let missed_by = (path.position(f64::from(note.time_ms)) - target).abs();
                // Half of how wide a note's hitbox is.
                assert!(missed_by.max_element() < 0.57, "{style:?} at {note:?}");
            }
            let mut time_ms = START_MS - 100.0;
            while time_ms < end_ms + 100.0 {
                let position = path.position(time_ms);
                let bounds = CURSOR_BOUNDS + 1e-3;
                assert!(
                    position.abs().cmple(bounds).all(),
                    "{style:?} is at {position} at {time_ms}"
                );
                time_ms += 1.0;
            }
        }
    }

    #[test]
    fn hard_rock_stays_in_the_grid_and_hits_every_note() {
        let changes = Changes {
            mods: [Mod::HardRock].into_iter().collect(),
            ..Changes::default()
        };
        let mut notes = notes();
        // The simultaneous ones at the end are now too far apart to hit both.
        notes.truncate(notes.len() - 4);
        notes.retain(|note| note.position.abs().max_element() <= 1.0);
        let (notes, _) = changes.notes(&notes);
        assert!(notes.iter().any(|note| note.position.x == 1.35));
        let end_ms = notes.last().unwrap().time_ms + 5000;
        for &style in Style::value_variants() {
            let path = plan(style, &notes, end_ms.into());
            for time_ms in 0..end_ms {
                let position = path.position(time_ms.into()).abs();
                let bounds = CURSOR_BOUNDS + 1e-3;
                assert!(position.cmple(bounds).all(), "{style:?} at {time_ms}");
            }
            for note in &notes {
                let missed_by = path.position(note.time_ms.into()) - note.position;
                assert!(
                    missed_by.abs().max_element() < 0.57,
                    "{style:?} at {note:?}"
                );
            }
        }
    }

    #[test]
    fn passes_through_the_middle_of_notes_on_time() {
        use Style::*;
        let notes = [
            note(100, -1.0, 0.0),
            note(300, 1.0, 1.0),
            note(420, 0.0, 1.3),
        ];
        for style in [
            Spline, Flower, Momentum, Bezier, Circular, Aggressive, Axis, Linear,
        ] {
            let path = plan(style, &notes, 420.0);
            for note in notes {
                let position = path.position(f64::from(note.time_ms));
                assert!(position.abs_diff_eq(note.position, 1e-3), "{style:?}");
            }
        }
    }

    #[test]
    fn spline_never_turns_sharply() {
        let notes = notes();
        let path = plan(Style::Spline, &notes, 60_000.0);
        // The last few notes are all but simultaneous, so are left out.
        let end = notes[notes.len() - 8].time_ms;
        let mut sharpest = 0.0f32;
        for ms in 0..end * 4 {
            let time_ms = f64::from(ms) / 4.0;
            let [a, b, c] = [-0.25, 0.0, 0.25].map(|step| path.position(time_ms + step));
            let (before, after) = (b - a, c - b);
            // Direction doesn't mean anything when it is hardly moving.
            if before.length().min(after.length()) > 5e-4 {
                sharpest = sharpest.max(before.angle_to(after).abs());
            }
        }
        assert!(sharpest < 0.35, "{sharpest}");
    }

    /// How much a path turns in total between two times.
    fn turning(path: &Path, from_ms: u32, to_ms: u32) -> f32 {
        let positions = (from_ms..=to_ms).map(|ms| path.position(f64::from(ms)));
        let positions: Vec<_> = positions.collect();
        let steps: Vec<_> = positions.windows(2).map(|p| p[1] - p[0]).collect();
        let turns = steps.windows(2).map(|s| s[0].angle_to(s[1]).abs());
        turns.sum()
    }

    #[test]
    fn spline_follows_streams_without_zigzagging() {
        // Close together, around half a circle.
        let notes: Vec<_> = (0..=20)
            .map(|i| {
                let position = Vec2::from_angle(i as f32 / 20.0 * PI);
                note(1000 + i * 40, position.x, position.y)
            })
            .collect();
        let path = plan(Style::Spline, &notes, 1800.0);
        let turned = turning(&path, 1200, 1600);
        assert!((turned - PI / 2.0).abs() < 0.1, "{turned}");
    }

    /// Those that are made of smooth curves.
    const CURVED: [Style; 5] = [
        Style::Flower,
        Style::Momentum,
        Style::Bezier,
        Style::Circular,
        Style::Aggressive,
    ];

    #[test]
    fn curved_styles_follow_close_streams_without_zigzagging() {
        // Around half a circle, after a jump.
        let mut notes = vec![note(600, -1.0, -1.0), note(800, 0.0, -1.0)];
        notes.extend((0..=20).map(|i| {
            let position = Vec2::from_angle(i as f32 / 20.0 * PI);
            note(1000 + i * 40, position.x, position.y)
        }));
        notes.push(note(2000, 1.0, -1.0));
        for style in CURVED {
            let path = plan(style, &notes, 2000.0);
            let turned = turning(&path, 1200, 1600);
            assert!((turned - PI / 2.0).abs() < 0.1, "{style:?}: {turned}");
            // It doesn't suddenly turn on the way in or out either.
            for time_ms in [1000.0, 1800.0] {
                let [a, b, c] = [-0.5, 0.0, 0.5].map(|step| path.position(time_ms + step));
                let turned = (b - a).angle_to(c - b).abs();
                assert!(turned < 0.2, "{style:?} at {time_ms}: {turned}");
            }
        }
    }

    #[test]
    fn curved_styles_dont_stop_for_repeated_notes_in_streams() {
        let cells = [(-1.0, 0.0), (0.0, 0.0), (1.0, 0.0), (1.0, -1.0)];
        let more = [(0.0, -1.0), (-1.0, -1.0)];
        let cells: Vec<_> = cells.into_iter().chain(more).collect();
        let notes: Vec<_> = (0..48)
            .map(|i| {
                let (x, y) = cells[i / 2 % cells.len()];
                note(1000 + i as u32 * 40, x, y)
            })
            .collect();
        for style in CURVED {
            let path = plan(style, &notes, 2880.0);
            for time_ms in 1400..2400 {
                let [from, to] = [0.0, 5.0].map(|step| path.position(f64::from(time_ms) + step));
                // A cell takes 80 ms.
                assert!(from.distance(to) > 0.01, "{style:?} stops at {time_ms}");
            }
            for note in &notes {
                let missed_by = path.position(note.time_ms.into()) - note.position;
                assert!(
                    missed_by.abs().max_element() < 0.57,
                    "{style:?} at {note:?}"
                );
            }
        }
    }

    #[test]
    fn spline_is_round_in_streams_around_the_grid() {
        let cells = [
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
        ];
        // Each cell once, then twice in the same time.
        for repeats in [1, 2] {
            let notes: Vec<_> = (0..24 * repeats)
                .map(|i| {
                    let (x, y) = cells[i / repeats % cells.len()];
                    note(1000 + (i * 80 / repeats) as u32, x, y)
                })
                .collect();
            let path = plan(Style::Spline, &notes, 2880.0);
            // Swaying in and out, or making small loops, would add to the one
            // turn that it takes to go around.
            let turned = turning(&path, 1660, 2300);
            assert!((turned - TAU).abs() < 0.2, "{turned} with {repeats}");
            for note in &notes {
                let missed_by = path.position(note.time_ms.into()) - note.position;
                assert!(missed_by.abs().max_element() < 0.57, "{note:?}");
            }
        }
    }

    #[test]
    fn spline_hits_repeated_notes_around_pauses() {
        let notes = [
            note(1000, 1.0, 0.0),
            note(1100, 0.0, 0.0),
            note(1200, 0.0, 0.0),
            note(3000, 1.0, 1.0),
            note(3100, 1.0, 1.0),
            note(3400, 0.0, 1.0),
        ];
        let path = plan(Style::Spline, &notes, 3400.0);
        for note in notes {
            let missed_by = path.position(note.time_ms.into()) - note.position;
            assert!(missed_by.abs().max_element() < 0.57, "{note:?}");
        }
    }

    #[test]
    fn keeps_moving_and_reaches_the_borders_in_pauses() {
        let notes = [
            note(0, 0.0, 0.0),
            note(6000, 1.0, 0.0),
            note(6100, 0.0, 1.0),
        ];
        let path = plan(Style::Spline, &notes, 6100.0);
        let positions: Vec<_> = (0..6000).map(|ms| path.position(f64::from(ms))).collect();
        let distance: f32 = positions.windows(2).map(|p| p[0].distance(p[1])).sum();
        assert!(distance > 15.0, "{distance}");
        let furthest = positions.iter().map(|p| p.abs().max_element());
        assert!(furthest.fold(0.0, f32::max) > CURSOR_BOUNDS.x - 0.05);
    }

    #[test]
    fn cursors_take_turns() {
        let notes = notes();
        let paths = Style::Spline.plan(&notes, 60_000.0, 3);
        assert_eq!(paths.len(), 3);
        // The last few notes are all but simultaneous.
        for (i, note) in notes[..notes.len() - 8].iter().enumerate() {
            let position = paths[i % 3].position(f64::from(note.time_ms));
            assert!(position.abs_diff_eq(note.position, 1e-3), "note {i}");
        }
    }

    #[test]
    fn only_bounces_when_nobody_is_playing() {
        // Each of 4 cursors has a note every 1200 ms.
        let mut notes: Vec<_> = (0..40).map(|i| note(i * 300, 0.0, 0.0)).collect();
        let distance = |notes: &[Note], from: u32| {
            let path = &Style::Linear.plan(notes, 20_000.0, 4)[0];
            let positions = (from..from + 1200).map(|ms| path.position(f64::from(ms)));
            let positions: Vec<_> = positions.collect();
            let steps = positions.windows(2).map(|p| p[0].distance(p[1]));
            steps.sum::<f32>()
        };
        assert!(distance(&notes, 4800) < 0.01);
        for note in &mut notes[20..] {
            note.time_ms += 2000;
        }
        assert!(distance(&notes, 4800) > 3.0);
    }

    #[test]
    fn map_without_notes() {
        for &style in Style::value_variants() {
            let path = plan(style, &[], 0.0);
            assert!(path.position(-500.0).is_finite());
        }
    }
}
