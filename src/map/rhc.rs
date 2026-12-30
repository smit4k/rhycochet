//! The game's own copies of the maps in its library. All integers are
//! little-endian. After a signature and version are the lengths of a JSON
//! description, the number of notes, and the length of the notes in bytes. The
//! audio is in a separate file.

use anyhow::{Context, Result, ensure};
use glam::Vec2;
use serde_json::Value;

use super::{Note, sspm};

pub const SIGNATURE: &[u8] = b"RHYCACHE";
const HEADER_LENGTH: usize = 24;
const NOTE_LENGTH: usize = 12;

/// What the game knows about a map, other than its notes.
#[derive(Debug, Clone, PartialEq)]
pub struct Description {
    pub id: String,
    pub title: String,
    pub mappers: Vec<String>,
    /// From 1 for the easiest to 5, or 0 if it isn't known.
    pub difficulty: u8,
    pub difficulty_name: String,
    pub star_rating: f64,
    pub length_ms: u32,
    /// Relative to the game's data folder.
    pub audio: Option<String>,
}

/// Reads only the description, which doesn't need the rest of the file.
pub fn parse_description(bytes: &[u8]) -> Result<Description> {
    ensure!(
        bytes.starts_with(SIGNATURE),
        "not a map from Rhythia's library"
    );
    ensure!(
        u32_at(bytes, 8)? == 1,
        "made by a version of Rhythia we don't know"
    );
    let length = u32_at(bytes, 12)? as usize;
    let json = bytes
        .get(HEADER_LENGTH..)
        .and_then(|rest| rest.get(..length))
        .context("unexpected end of file")?;
    let json: Value = serde_json::from_slice(json).context("in the description")?;

    let text = |name: &str| {
        let text = json[name].as_str().map(str::trim).unwrap_or_default();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let difficulty = json["Difficulty"].as_u64();
    let difficulty = difficulty.and_then(|id| id.try_into().ok()).unwrap_or(0);
    let mappers = json["Mappers"].as_array().into_iter().flatten();
    Ok(Description {
        id: text("LegacyId").unwrap_or_default(),
        title: text("Title").or(text("SongName")).unwrap_or_default(),
        mappers: mappers
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        difficulty,
        difficulty_name: text("CustomDifficultyName")
            .unwrap_or_else(|| sspm::standard_difficulty(difficulty)),
        star_rating: json["StarRating"].as_f64().unwrap_or(0.0),
        length_ms: json["Duration"].as_u64().unwrap_or(0) as u32,
        audio: text("AudioFileName"),
    })
}

pub fn parse(bytes: &[u8]) -> Result<(Description, Vec<Note>)> {
    let description = parse_description(bytes)?;
    let start = HEADER_LENGTH + u32_at(bytes, 12)? as usize;
    let count = u32_at(bytes, 16)? as usize;
    let notes = bytes
        .get(start..)
        .and_then(|notes| notes.get(..count.checked_mul(NOTE_LENGTH)?))
        .context("unexpected end of file")?;
    let mut notes: Vec<_> = notes
        .chunks_exact(NOTE_LENGTH)
        .map(|note| {
            let part = |i: usize| [note[i], note[i + 1], note[i + 2], note[i + 3]];
            // The top left of the grid is (0, 0), and the bottom right (2, 2).
            let position = Vec2::new(f32::from_le_bytes(part(4)), f32::from_le_bytes(part(8)));
            Note {
                time_ms: i32::from_le_bytes(part(0)).max(0) as u32,
                position: Vec2::new(position.x - 1.0, 1.0 - position.y),
            }
        })
        .collect();
    notes.sort_by_key(|note| note.time_ms);
    Ok((description, notes))
}

fn u32_at(bytes: &[u8], position: usize) -> Result<u32> {
    let bytes = bytes
        .get(position..position + 4)
        .context("unexpected end of file")?;
    Ok(u32::from_le_bytes(bytes.try_into()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(json: &str, notes: &[(i32, f32, f32)]) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        for value in [1, json.len(), notes.len(), notes.len() * NOTE_LENGTH] {
            bytes.extend((value as u32).to_le_bytes());
        }
        bytes.extend(json.as_bytes());
        for (time, x, y) in notes {
            bytes.extend(time.to_le_bytes());
            bytes.extend(x.to_le_bytes());
            bytes.extend(y.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn reads_a_map() {
        let json = r#"{"Title": "Song", "Mappers": ["a", "b"], "Difficulty": 3,
            "CustomDifficultyName": "", "StarRating": 3.5, "Duration": 20,
            "AudioFileName": "/cache/audio/x"}"#;
        let (map, notes) = parse(&file(json, &[(20, 1.0, 1.0), (10, 2.0, 0.0)])).unwrap();
        assert_eq!(map.title, "Song");
        assert_eq!((map.difficulty, &*map.difficulty_name), (3, "Hard"));
        assert_eq!(map.mappers, ["a", "b"]);
        assert_eq!((map.star_rating, map.length_ms), (3.5, 20));
        assert_eq!(map.audio.as_deref(), Some("/cache/audio/x"));
        let expected = [(10, Vec2::ONE), (20, Vec2::ZERO)];
        assert_eq!(
            notes,
            expected.map(|(time_ms, position)| Note { time_ms, position })
        );
    }

    #[test]
    fn bad_input_is_an_error() {
        let good = file("{}", &[(0, 0.0, 0.0)]);
        assert!(parse(&good).is_ok());
        for length in 0..good.len() {
            assert!(parse(&good[..length]).is_err(), "{length} bytes");
        }
        let mut newer = good;
        newer[8] = 2;
        assert!(parse(&newer).is_err());
    }
}
