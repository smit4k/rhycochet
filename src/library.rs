//! The maps that can be chosen from.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::game::{data_folder, database};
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
    /// Not known for some maps that were opened a long time ago.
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
            star_rating: Some(map.star_rating),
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
    let ratings = ratings_of(None);
    let mut entries: Vec<_> = files
        .into_iter()
        .flatten()
        .filter_map(|file| {
            let path = file.ok()?.path();
            let map = describe(&std::fs::read(&path).ok()?).ok()?;
            let rating = ratings.get(path.file_name()?);
            Some(Entry {
                star_rating: Some(rating.copied().unwrap_or(map.star_rating)),
                path,
                title: map.title,
                mappers: map.mappers.join(", "),
                difficulty: map.difficulty,
                difficulty_name: map.difficulty_name,
                length_ms: map.length_ms,
            })
        })
        .collect();
    sort(&mut entries);
    entries
}

/// The ratings that the game has now for the maps in its library, or for only
/// one of them, by the names of their files. There are none if it can't be read.
pub fn ratings_of(map: Option<&Path>) -> HashMap<OsString, f64> {
    let read = || -> Result<_> {
        let name = match map {
            Some(path) if !is_in_library(path) => return Ok(HashMap::new()),
            Some(path) => path.file_name().unwrap_or_default().to_string_lossy(),
            None => "".into(),
        };
        let database = database()?;
        let mut query = database.prepare(
            "SELECT Path, StarRating FROM Maps WHERE StarRating > 0 AND Path LIKE '%' || ?",
        )?;
        let rows = query.query_map([name], |row| {
            let path: String = row.get(0)?;
            let name = Path::new(&path).file_name().unwrap_or_default().to_owned();
            Ok((name, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    read().unwrap_or_default()
}

pub fn is_in_library(path: &Path) -> bool {
    data_folder().is_some_and(|folder| path.parent() == Some(&folder.join("cache/maps")))
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|entry| (entry.title.to_lowercase(), entry.length_ms));
}

/// Lists the maps in a folder and any folders inside it. Any that can't be read
/// are left out.
pub fn maps_in(folder: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            // This is false for links to folders, which could go in circles.
            if file.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
                continue;
            }
            let extension = path.extension().unwrap_or_default();
            if (extension.eq_ignore_ascii_case("sspm") || extension.eq_ignore_ascii_case("rhc"))
                && let Ok(map) = Map::load(&path)
            {
                entries.push(Entry::from_map(&path, &map));
            }
        }
    }
    entries
}

/// Adds maps to a list of others, keeping it in order. Those that are the same
/// as one that is there already are left out.
pub fn merge(entries: &mut Vec<Entry>, others: Vec<Entry>) {
    let name = |entry: &Entry| {
        let details = [&entry.title, &entry.mappers, &entry.difficulty_name];
        details.map(|text| text.to_lowercase())
    };
    let mut known: HashMap<_, Vec<u32>> = HashMap::new();
    for entry in &*entries {
        known.entry(name(entry)).or_default().push(entry.length_ms);
    }
    entries.extend(others.into_iter().filter(|entry| {
        let lengths = known.get(&name(entry)).into_iter().flatten();
        // The game doesn't always measure length in the same way.
        !lengths
            .into_iter()
            .any(|&length| length.abs_diff(entry.length_ms) < 3000)
    }));
    sort(entries);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            path: PathBuf::new(),
            title: "Dendei - gabe power".to_owned(),
            mappers: "mm1678YT".to_owned(),
            difficulty: 3,
            difficulty_name: "Brain Dog?".to_owned(),
            star_rating: None,
            length_ms: 0,
        }
    }

    #[test]
    fn merging_leaves_out_copies() {
        let with = |title: &str, length_ms| Entry {
            title: title.to_owned(),
            length_ms,
            ..entry()
        };
        let mut entries = vec![with("b", 60_000)];
        merge(
            &mut entries,
            vec![
                with("c", 0),
                with("B", 59_500),
                with("b", 90_000),
                with("A", 0),
            ],
        );
        let titles: Vec<_> = entries.iter().map(|entry| &*entry.title).collect();
        assert_eq!(titles, ["A", "b", "b", "c"]);
    }

    #[test]
    fn search_needs_every_word() {
        let entry = entry();
        assert!(entry.matches(&[]));
        assert!(entry.matches(&["power", "mm1678yt", "dog"]));
        assert!(!entry.matches(&["power", "cat"]));
    }
}
