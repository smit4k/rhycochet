//! Ways to play a map other than how it was made.
//!
//! These are made to the notes and the song beforehand, so that everything else
//! only has to deal with a map that starts at 0 and plays at a normal speed.

use std::ops::RangeInclusive;

use anyhow::{Result, ensure};
use clap::ValueEnum;
use glam::Vec2;

use crate::map::Note;

/// What the speed and pitch can be.
pub const SPEEDS: RangeInclusive<f32> = 0.5..=2.0;

/// How much further apart notes are with hard rock.
const HARD_ROCK_SCALE: f32 = 1.35;

/// The game's mods that change how it looks. What they do is based on its old
/// version, Sound Space Plus, as the source of the current one isn't available:
/// https://github.com/Rhythia/sound-space-plus
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Mod {
    /// Swaps left and right
    Mirror,
    /// Swaps up and down as well
    DoubleMirror,
    /// Notes are further apart
    HardRock,
    /// Notes vanish before they arrive
    Ghost,
    /// Notes fade a bit before they arrive
    HalfGhost,
    /// Notes fly in from all over the place
    Chaos,
}

impl Mod {
    /// Which can't be used at the same time, as it does the same but more or
    /// less so.
    fn alternative(self) -> Option<Self> {
        match self {
            Self::Mirror => Some(Self::DoubleMirror),
            Self::DoubleMirror => Some(Self::Mirror),
            Self::Ghost => Some(Self::HalfGhost),
            Self::HalfGhost => Some(Self::Ghost),
            Self::HardRock | Self::Chaos => None,
        }
    }
}

/// Which mods are on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods(u8);

impl Mods {
    pub fn has(self, option: Mod) -> bool {
        self.0 & (1 << option as u8) != 0
    }

    /// Turns one on or off.
    pub fn toggle(&mut self, option: Mod) {
        self.0 ^= 1 << option as u8;
        if let Some(other) = option.alternative()
            && self.has(option)
        {
            self.0 &= !(1 << other as u8);
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Mod> {
        let all = Mod::value_variants().iter().copied();
        all.filter(move |&option| self.has(option))
    }
}

impl FromIterator<Mod> for Mods {
    fn from_iter<T: IntoIterator<Item = Mod>>(options: T) -> Self {
        let mut mods = Self::default();
        for option in options {
            if !mods.has(option) {
                mods.toggle(option);
            }
        }
        mods
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Changes {
    pub speed: f32,
    /// This doesn't depend on the speed.
    pub pitch: f32,
    /// Where in the song to start.
    pub start_ms: u32,
    /// Where in the song to end, if that isn't when it does.
    pub end_ms: Option<u32>,
    pub mods: Mods,
}

impl Default for Changes {
    fn default() -> Self {
        Self {
            speed: 1.0,
            pitch: 1.0,
            start_ms: 0,
            end_ms: None,
            mods: Mods::default(),
        }
    }
}

impl Changes {
    /// Only what changes how the song sounds.
    pub fn of_song(self) -> Self {
        Self {
            mods: Mods::default(),
            ..self
        }
    }

    /// Whether there is something to play, in a map this long.
    pub fn check(&self, length_ms: f64) -> Result<()> {
        ensure!(
            f64::from(self.start_ms) < length_ms,
            "the map ends before the start time"
        );
        ensure!(
            self.end_ms.is_none_or(|end_ms| end_ms > self.start_ms),
            "the end time has to be after the start time"
        );
        Ok(())
    }

    /// When something in the song is played.
    pub fn played_ms(&self, song_ms: f64) -> f64 {
        (song_ms - f64::from(self.start_ms)) / f64::from(self.speed)
    }

    /// What part of the song is played at a certain time.
    pub fn song_ms(&self, played_ms: f64) -> f64 {
        f64::from(self.start_ms) + played_ms * f64::from(self.speed)
    }

    /// How far notes are from the middle compared to normal, which is negative
    /// if they are on the other side.
    pub fn scale(&self) -> Vec2 {
        let side = |flipped| if flipped { -1.0 } else { 1.0 };
        let both = self.mods.has(Mod::DoubleMirror);
        let sides = Vec2::new(side(both || self.mods.has(Mod::Mirror)), side(both));
        // The borders stay where they are, but even the outer notes can still be
        // hit from inside them.
        let is_hard_rock = self.mods.has(Mod::HardRock);
        sides * if is_hard_rock { HARD_ROCK_SCALE } else { 1.0 }
    }

    /// The notes that are played and how many were left out before them.
    pub fn notes(&self, notes: &[Note]) -> (Vec<Note>, usize) {
        let end_ms = self.end_ms.unwrap_or(u32::MAX);
        let start = notes.partition_point(|note| note.time_ms < self.start_ms);
        let end = notes.partition_point(|note| note.time_ms <= end_ms);
        let scale = self.scale();
        let played = notes[start..end.max(start)].iter().map(|note| Note {
            time_ms: self.played_ms(note.time_ms.into()).round() as u32,
            position: note.position * scale,
        });
        (played.collect(), start)
    }
}

/// Reads a speed or pitch, such as 1.25 or 1.25x.
pub fn parse_speed(text: &str) -> Result<f32, String> {
    let speed = text.trim_end_matches('x').parse().ok();
    let speed = speed.filter(|speed| SPEEDS.contains(speed));
    speed.ok_or_else(|| "it has to be from 0.5 to 2".to_owned())
}

/// Reads minutes and seconds, or only seconds, as milliseconds.
pub fn parse_time(text: &str) -> Result<u32, String> {
    let (minutes, seconds) = text.split_once(':').unwrap_or(("0", text));
    let time = minutes.parse::<u32>().ok().zip(seconds.parse::<f64>().ok());
    let time = time.filter(|(_, seconds)| (0.0..1e6).contains(seconds));
    let ms = time.map(|(minutes, seconds)| f64::from(minutes) * 6e4 + seconds * 1e3);
    let ms = ms.filter(|&ms| ms < f64::from(u32::MAX));
    ms.map(|ms| ms.round() as u32)
        .ok_or_else(|| "it has to be like 1:30 or 90".to_owned())
}

/// Minutes and seconds, leaving out any less than that.
pub fn format_length(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Like [`format_length`], but exact, so that [`parse_time`] reads the same.
pub fn format_time(ms: u32) -> String {
    let text = format_length(ms);
    match ms % 1000 {
        0 => text,
        rest => format!("{text}.{rest:03}").trim_end_matches('0').to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes() -> Vec<Note> {
        let note = |time_ms, x, y| Note {
            time_ms,
            position: Vec2::new(x, y),
        };
        vec![
            note(1000, 1.0, 0.5),
            note(2000, 0.0, 1.0),
            note(3000, -1.0, 0.0),
        ]
    }

    #[test]
    fn nothing_changes_by_default() {
        assert_eq!(Changes::default().notes(&notes()), (notes(), 0));
    }

    #[test]
    fn speed_start_and_end() {
        let changes = Changes {
            speed: 1.25,
            start_ms: 1500,
            end_ms: Some(2000),
            ..Changes::default()
        };
        let (played, skipped) = changes.notes(&notes());
        assert_eq!(played.iter().map(|n| n.time_ms).collect::<Vec<_>>(), [400]);
        assert_eq!(skipped, 1);
        assert_eq!(changes.song_ms(400.0), 2000.0);
        assert_eq!(changes.song_ms(changes.played_ms(777.0)).round(), 777.0);
        assert!(changes.check(1600.0).is_ok());
        assert!(changes.check(1500.0).is_err());
        let backwards = Changes {
            end_ms: Some(1500),
            ..changes
        };
        assert!(backwards.check(9000.0).is_err());
        assert_eq!(backwards.notes(&notes()).0, []);
    }

    #[test]
    fn mirrors() {
        for (option, expected) in [
            (Mod::Mirror, Vec2::new(-1.0, 0.5)),
            (Mod::DoubleMirror, Vec2::new(-1.0, -0.5)),
        ] {
            let changes = Changes {
                mods: Mods::from_iter([option]),
                ..Changes::default()
            };
            assert_eq!(changes.notes(&notes()).0[0].position, expected);
        }
    }

    #[test]
    fn alternatives_replace_each_other() {
        let mut mods = Mods::from_iter([Mod::Ghost, Mod::Chaos, Mod::HalfGhost]);
        let on = |mods: Mods| mods.iter().collect::<Vec<_>>();
        assert_eq!(on(mods), [Mod::HalfGhost, Mod::Chaos]);
        mods.toggle(Mod::Ghost);
        assert_eq!(on(mods), [Mod::Ghost, Mod::Chaos]);
        mods.toggle(Mod::Ghost);
        assert_eq!(on(mods), [Mod::Chaos]);
    }

    #[test]
    fn lengths() {
        assert_eq!(format_length(0), "0:00");
        assert_eq!(format_length(125_999), "2:05");
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("90"), Ok(90_000));
        assert_eq!(parse_time("1:30.5"), Ok(90_500));
        for wrong in ["", "1:", "-5", "1:2:3", "nan", "99999999:0"] {
            assert!(parse_time(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn speeds() {
        assert_eq!(parse_speed("1.25x"), Ok(1.25));
        assert!(parse_speed("3").is_err() && parse_speed("nan").is_err());
    }

    #[test]
    fn times_are_read_as_they_are_written() {
        for (ms, text) in [(0, "0:00"), (90_500, "1:30.5"), (5_042, "0:05.042")] {
            assert_eq!(format_time(ms), text);
            assert_eq!(parse_time(text), Ok(ms));
        }
    }
}
