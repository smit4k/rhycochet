//! The installed copy of Rhythia: its built-in files and the player's settings.
//! Nothing of the game's is included in this program, so it has to be there.

mod files;
mod profile;
mod skin;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use glam::Vec3;
use rusqlite::{Connection, OpenFlags};

use crate::audio::{Sound, Sounds};

pub use files::GameFiles;
pub use profile::data_folder;
pub use profile::{BackgroundImage, Cursor, Fit, Placement, Profile, Rays, Trail};

/// The game's maps and scores. They are never changed, as they belong to it.
pub fn database() -> Result<Connection> {
    let folder = data_folder().context("could not find Rhythia's data folder")?;
    let path = folder.join("rhythia.db");
    ensure!(path.is_file(), "could not find Rhythia's maps and scores");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(path, flags).context("could not open Rhythia's maps and scores")
}

/// Everything that decides how the game looks for a particular player.
pub struct Game {
    pub files: GameFiles,
    pub profile: Profile,
}

impl Game {
    /// The game is found automatically if a path to its executable isn't given.
    pub fn load(executable: Option<&Path>, profile: Profile) -> Result<Self> {
        Ok(Self {
            files: match executable {
                Some(path) => GameFiles::open(path)?,
                None => GameFiles::find()?,
            },
            profile,
        })
    }

    /// What hits and misses sound like. A sound that can't be used, such as one
    /// that is on someone else's computer, isn't worth stopping for.
    pub fn sounds(&self) -> Sounds {
        let profile = &self.profile;
        let sound = |name: &str| {
            let bytes = profile.read(&self.files, name)?;
            Sound::decode(bytes)
        };
        let hit = profile.hit_sound.as_deref();
        let miss = profile.miss_sound.as_deref();
        Sounds {
            hit: hit.and_then(|name| {
                let default = || sound(profile::DEFAULT_HIT_SOUND);
                sound(name).or_else(|_| default()).ok()
            }),
            miss: miss.and_then(|name| sound(name).ok()),
            volume: profile.hit_volume,
        }
    }

    /// The colours that notes cycle through, in sRGB.
    pub fn note_colours(&self) -> Result<Vec<Vec3>> {
        let name = &self.profile.colour_set;
        let text = String::from_utf8(self.profile.read(&self.files, name)?)?;
        let colours: Option<Vec<_>> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(parse_colour)
            .collect();
        colours
            .filter(|colours| !colours.is_empty())
            .with_context(|| format!("{name} is not a list of colours"))
    }
}

/// Parses a colour like "#ff8000".
fn parse_colour(text: &str) -> Option<Vec3> {
    let digits = text.trim_start_matches(['#', '\u{feff}']);
    let value = u32::from_str_radix(digits.get(..6)?, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some(Vec3::new(r.into(), g.into(), b.into()) / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(parse_colour("#ff0000"), Some(Vec3::X));
        assert_eq!(
            parse_colour("800000"),
            Some(Vec3::new(128.0 / 255.0, 0.0, 0.0))
        );
        assert_eq!(parse_colour("#ff"), None);
        assert_eq!(parse_colour("red!!!"), None);
    }
}
