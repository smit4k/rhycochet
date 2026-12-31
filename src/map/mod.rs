//! Maps, independent of the file format they came from.

mod rhc;
mod sspm;

use std::path::Path;

use anyhow::{Context, Result};
use glam::Vec2;

use crate::{library, stars};

pub use rhc::parse_description as describe;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    pub time_ms: u32,
    /// Centre of the note in the game client's coordinates: the middle of the
    /// grid is the origin, +X is right, +Y is up, and grid cells are 1 apart.
    /// The 3x3 grid's cell centres are therefore -1, 0 and 1 on each axis, but
    /// "quantum" notes can be anywhere, including outside the grid.
    pub position: Vec2,
}

#[derive(Debug, Clone)]
pub struct Map {
    /// What it calls itself, or empty if it isn't known.
    pub id: String,
    /// Usually "Artist - Song".
    pub title: String,
    pub mappers: Vec<String>,
    /// From 1 for the easiest to 5, or 0 if it isn't known.
    pub difficulty: u8,
    /// The mapper's own name for the difficulty, or else the standard one.
    pub difficulty_name: String,
    /// The game's rating, or else the one that it would give it.
    pub star_rating: f64,
    /// Sorted by time. Notes at the same time keep their order in the file.
    pub notes: Vec<Note>,
    /// The encoded audio file, normally MP3 or OGG.
    pub audio: Option<Vec<u8>>,
}

impl Map {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let mut map = if bytes.starts_with(rhc::SIGNATURE) {
            Self::from_library(path, &bytes)
        } else {
            Self::from_sspm(&bytes)
        }
        .with_context(|| format!("could not parse {}", path.display()))?;
        // Those in files are from before the game last changed how it does it.
        let known = library::ratings_of(Some(path)).into_values().next();
        map.star_rating = known.unwrap_or_else(|| stars::rate(&map.notes));
        Ok(map)
    }

    /// Loads a map from the game's library, which is at `cache/maps` in its
    /// data folder.
    fn from_library(path: &Path, bytes: &[u8]) -> Result<Self> {
        let (map, notes) = rhc::parse(bytes)?;
        let audio = match map.audio {
            Some(name) => {
                let folder = path.ancestors().nth(3).unwrap_or(Path::new(""));
                let path = folder.join(name.trim_start_matches(['/', '\\']));
                let audio = std::fs::read(&path);
                Some(audio.with_context(|| format!("could not read {}", path.display()))?)
            }
            None => None,
        };
        Ok(Self {
            id: map.id,
            title: map.title,
            mappers: map.mappers,
            difficulty: map.difficulty,
            difficulty_name: map.difficulty_name,
            star_rating: map.star_rating,
            notes,
            audio,
        })
    }

    pub fn from_sspm(bytes: &[u8]) -> Result<Self> {
        sspm::parse(bytes)
    }
}
