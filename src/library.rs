//! The maps that can be chosen from.

use std::path::{Path, PathBuf};

use crate::game::data_folder;
use crate::map::{Map, describe};

/// Enough about a map to list it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub mappers: String,
    /// From 1 for the easiest to 5, or 0 if it isn't known.
    pub difficulty: u8,
    pub difficulty_name: String,
    /// Not known for maps that aren't from the game's library.
    pub star_rating: Option<f64>,
    pub length_ms: u32,
}

impl Entry {
    pub fn from_map(path: &Path, map: &Map) -> Self {
        Self {
            path: path.to_owned(),
            title: map.title.clone(),
            mappers: map.mappers.join(", "),
            difficulty: map.difficulty,
            difficulty_name: map.difficulty_name.clone(),
            star_rating: None,
            length_ms: map.notes.last().map_or(0, |note| note.time_ms),
        }
    }

    /// Whether every word is somewhere in its details. The words must be in
    /// lower case.
    pub fn matches(&self, words: &[&str]) -> bool {
        let details =
            format!("{} {} {}", self.title, self.mappers, self.difficulty_name).to_lowercase();
        words.iter().all(|word| details.contains(word))
    }
}

/// Lists the maps in the game's library by title. Any that can't be read are
/// left out.
pub fn game_maps() -> Vec<Entry> {
    let files = data_folder().and_then(|folder| std::fs::read_dir(folder.join("cache/maps")).ok());
    let mut entries: Vec<_> = files
        .into_iter()
        .flatten()
        .filter_map(|file| {
            let path = file.ok()?.path();
            let map = describe(&std::fs::read(&path).ok()?).ok()?;
            Some(Entry {
                path,
                title: map.title,
                mappers: map.mappers.join(", "),
                difficulty: map.difficulty,
                difficulty_name: map.difficulty_name,
                star_rating: Some(map.star_rating),
                length_ms: map.length_ms,
            })
        })
        .collect();
    entries.sort_by_cached_key(|entry| (entry.title.to_lowercase(), entry.length_ms));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_needs_every_word() {
        let entry = Entry {
            path: PathBuf::new(),
            title: "Dendei - gabe power".to_owned(),
            mappers: "mm1678YT".to_owned(),
            difficulty: 3,
            difficulty_name: "Brain Dog?".to_owned(),
            star_rating: None,
            length_ms: 0,
        };
        assert!(entry.matches(&[]));
        assert!(entry.matches(&["power", "mm1678yt", "dog"]));
        assert!(!entry.matches(&["power", "cat"]));
    }
}
