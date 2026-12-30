//! Cursor movement. A mover plans its whole path when it is created, after
//! which the cursor position is a pure function of time.

mod movers;
mod path;
mod spline;

use clap::ValueEnum;
use glam::Vec2;

pub use path::{PIXELS_PER_CELL, Path};

use crate::map::Note;

/// How far the open-source client lets the cursor get from the centre on each axis: half
/// the 3-wide grid, less half the 0.2625-wide cursor.
pub const CURSOR_BOUNDS: Vec2 = Vec2::splat(1.5 - 0.2625 / 2.0);

/// When the cursor starts moving, which is as the song's lead-in does.
pub const START_MS: f64 = -1500.0;

pub trait Mover: Send {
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
    /// `notes` must be sorted by time. The dance goes on until `end_ms`.
    pub fn plan(self, notes: &[Note], end_ms: f64) -> Path {
        let points = path::waypoints(notes, end_ms);
        Path::new(match self {
            Self::Spline => spline::spline(&points),
            Self::Flower => movers::flower(&points),
            Self::Momentum => movers::momentum(&points),
            Self::Bezier => movers::bezier(&points),
            Self::Circular => movers::circular(&points),
            Self::Aggressive => movers::aggressive(&points),
            Self::Axis => movers::axis(&points),
            Self::Pippi => movers::pippi(&points),
            Self::Exgon => movers::exgon(&points),
            Self::Linear => movers::linear(&points),
        })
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
}

impl Default for Options {
    fn default() -> Self {
        Self {
            style: Style::default(),
            cursor: Cursor::default(),
            size: 12.0,
            length: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(time_ms: u32, x: f32, y: f32) -> Note {
        Note {
            time_ms,
            position: Vec2::new(x, y),
        }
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
            let path = style.plan(&notes, end_ms);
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
            let path = style.plan(&notes, 420.0);
            for note in notes {
                let position = path.position(f64::from(note.time_ms));
                assert!(position.abs_diff_eq(note.position, 1e-3), "{style:?}");
            }
        }
    }

    #[test]
    fn spline_never_turns_sharply() {
        let notes = notes();
        let path = Style::Spline.plan(&notes, 60_000.0);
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

    #[test]
    fn keeps_moving_and_reaches_the_borders_in_pauses() {
        let notes = [
            note(0, 0.0, 0.0),
            note(6000, 1.0, 0.0),
            note(6100, 0.0, 1.0),
        ];
        let path = Style::Spline.plan(&notes, 6100.0);
        let positions: Vec<_> = (0..6000).map(|ms| path.position(f64::from(ms))).collect();
        let distance: f32 = positions.windows(2).map(|p| p[0].distance(p[1])).sum();
        assert!(distance > 15.0, "{distance}");
        let furthest = positions.iter().map(|p| p.abs().max_element());
        assert!(furthest.fold(0.0, f32::max) > CURSOR_BOUNDS.x - 0.05);
    }

    #[test]
    fn map_without_notes() {
        for &style in Style::value_variants() {
            let path = style.plan(&[], 0.0);
            assert!(path.position(-500.0).is_finite());
        }
    }
}
