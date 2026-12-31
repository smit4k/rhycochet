//! What the launcher remembers for next time.

use std::ops::Range;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use serde_json::{Value, json};

use super::Look;
use crate::changes::{Changes, Mod, SPEEDS};
use crate::dance::{MAX_CURSORS, Options};
use crate::knockout::{Ranking, Rule};
use crate::library::Entry;
use crate::record;
use crate::settings::{Settings, name, named};

/// How many opened maps are remembered.
const MAX_OPENED: usize = 20;

/// What a cursor's size and the length of its trail can be.
pub const SIZES: Range<f32> = 4.0..30.0;
pub const LENGTHS: Range<f32> = 0.2..3.0;

#[derive(Debug, PartialEq)]
pub struct Saved {
    /// Maps opened from files, newest first.
    pub opened: Vec<Entry>,
    pub selected: Option<PathBuf>,
    pub look: Look,
    pub show_hud: bool,
    pub dance: Options,
    /// When it starts and ends isn't saved, as that is only for one map.
    pub changes: Changes,
    pub settings: Settings,
    /// A folder with maps to list as well as those in the game's library.
    pub maps_folder: Option<PathBuf>,
    /// For knockouts.
    pub rule: Rule,
    pub ranking: Ranking,
    /// Where to save videos, if it isn't the usual place.
    pub videos_folder: Option<PathBuf>,
    /// Where ffmpeg is, if it had to be asked for.
    pub ffmpeg: Option<PathBuf>,
    /// The game's executable, if it had to be asked for.
    pub game: Option<PathBuf>,
}

impl Saved {
    /// Anything that can't be read is left at its default.
    pub fn load() -> Self {
        let text = file().and_then(|file| std::fs::read_to_string(file).ok());
        let json = text.and_then(|text| serde_json::from_str(&text).ok());
        let mut saved = Self::from_json(&json.unwrap_or_default());
        saved.opened.retain(|entry| entry.path.is_file());
        saved
    }

    /// Nothing here is important enough to interrupt anyone if it can't be
    /// saved.
    pub fn save(&self) {
        if let Some(file) = file()
            && let Some(folder) = file.parent()
            && std::fs::create_dir_all(folder).is_ok()
        {
            let _ = std::fs::write(&file, format!("{:#}", self.to_json()));
        }
    }

    pub fn videos_folder(&self) -> PathBuf {
        let folder = self.videos_folder.clone();
        folder.unwrap_or_else(record::default_folder)
    }

    /// Finds ffmpeg, if it is anywhere.
    pub fn ffmpeg(&self) -> Option<PathBuf> {
        let chosen = self.ffmpeg.clone().filter(|path| path.is_file());
        chosen.or_else(record::find_ffmpeg)
    }

    pub fn add_opened(&mut self, entry: Entry) {
        self.opened.retain(|other| other.path != entry.path);
        self.opened.insert(0, entry);
        self.opened.truncate(MAX_OPENED);
    }

    pub fn from_json(json: &Value) -> Self {
        let path = |value: &Value| value.as_str().map(PathBuf::from);
        let opened = json["opened"].as_array().into_iter().flatten();
        Self {
            opened: opened
                .filter_map(|entry| {
                    let text = |name: &str| entry[name].as_str().unwrap_or_default().to_owned();
                    Some(Entry {
                        path: path(&entry["path"])?,
                        title: text("title"),
                        mappers: text("mappers"),
                        difficulty: entry["difficulty"].as_u64().unwrap_or(0) as u8,
                        difficulty_name: text("difficulty_name"),
                        star_rating: entry["star_rating"].as_f64(),
                        length_ms: entry["length_ms"].as_u64().unwrap_or(0) as u32,
                    })
                })
                .collect(),
            selected: path(&json["selected"]),
            look: match (json["look"].as_str(), path(&json["look_file"])) {
                (Some("current"), _) => Look::Current,
                (Some("file"), Some(path)) => Look::File(path),
                _ => Look::Stock,
            },
            show_hud: json["show_hud"].as_bool().unwrap_or(true),
            dance: dance_from_json(&json["dance"]),
            changes: changes_from_json(&json["changes"]),
            settings: Settings::from_json(&json["settings"]),
            maps_folder: path(&json["maps_folder"]),
            // Before there was a ranking this was only the rule, from when there
            // was another default. That was saved even if nobody chose it.
            rule: named(&json["knockout"]["out_after"]),
            ranking: named(&json["knockout"]["rank_by"]),
            videos_folder: path(&json["videos_folder"]),
            ffmpeg: path(&json["ffmpeg"]),
            game: path(&json["game"]),
        }
    }

    fn to_json(&self) -> Value {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let (look, look_file) = match &self.look {
            Look::Stock => ("stock", None),
            Look::Current => ("current", None),
            Look::File(path) => ("file", Some(text(path))),
        };
        let opened: Vec<_> = self
            .opened
            .iter()
            .map(|entry| {
                json!({
                    "path": text(&entry.path),
                    "title": entry.title,
                    "mappers": entry.mappers,
                    "difficulty": entry.difficulty,
                    "difficulty_name": entry.difficulty_name,
                    "star_rating": entry.star_rating,
                    "length_ms": entry.length_ms,
                })
            })
            .collect();
        json!({
            "opened": opened,
            "selected": self.selected.as_deref().map(text),
            "look": look,
            "look_file": look_file,
            "show_hud": self.show_hud,
            "dance": {
                "style": name(self.dance.style),
                "cursor": name(self.dance.cursor),
                "size": self.dance.size,
                "length": self.dance.length,
                "tag": self.dance.tag,
                "mirror": self.dance.mirror,
            },
            "changes": {
                "speed": self.changes.speed,
                "pitch": self.changes.pitch,
                "mods": self.changes.mods.iter().map(name).collect::<Vec<_>>(),
            },
            "settings": self.settings.to_json(),
            "maps_folder": self.maps_folder.as_deref().map(text),
            "knockout": {
                "out_after": name(self.rule),
                "rank_by": name(self.ranking),
            },
            "videos_folder": self.videos_folder.as_deref().map(text),
            "ffmpeg": self.ffmpeg.as_deref().map(text),
            "game": self.game.as_deref().map(text),
        })
    }
}

fn changes_from_json(json: &Value) -> Changes {
    let speed = |name: &str| {
        let speed = json[name].as_f64().map(|speed| speed as f32);
        speed.map_or(1.0, |speed| speed.clamp(*SPEEDS.start(), *SPEEDS.end()))
    };
    let mods = json["mods"].as_array().into_iter().flatten();
    Changes {
        speed: speed("speed"),
        pitch: speed("pitch"),
        mods: mods
            .filter_map(|name| Mod::from_str(name.as_str()?, true).ok())
            .collect(),
        ..Changes::default()
    }
}

fn dance_from_json(json: &Value) -> Options {
    let default = Options::default();
    let number = |name: &str, range: Range<f32>, default| {
        let number = json[name].as_f64().map(|number| number as f32);
        number.map_or(default, |number| number.clamp(range.start, range.end))
    };
    let count = |name: &str| {
        let count = json[name].as_u64().unwrap_or(1);
        count.clamp(1, MAX_CURSORS as u64) as usize
    };
    Options {
        style: named(&json["style"]),
        cursor: named(&json["cursor"]),
        size: number("size", SIZES, default.size),
        length: number("length", LENGTHS, default.length),
        tag: count("tag"),
        mirror: count("mirror"),
    }
}

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|folder| PathBuf::from(folder).join("rhycochet/launcher.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dance::{Cursor, Style};

    fn entry(name: &str) -> Entry {
        Entry {
            path: name.into(),
            title: name.to_owned(),
            mappers: String::new(),
            difficulty: 3,
            difficulty_name: "Hard".to_owned(),
            star_rating: Some(4.5),
            length_ms: 5,
        }
    }

    #[test]
    fn defaults_are_the_games_own_look_with_a_hud() {
        let saved = Saved::from_json(&Value::Null);
        assert_eq!(saved.look, Look::Stock);
        assert!(saved.show_hud && saved.opened.is_empty());
        assert_eq!(saved.dance, Options::default());
        assert_eq!(saved.changes, Changes::default());
        assert_eq!(saved.settings, Settings::default());
    }

    #[test]
    fn survives_being_saved() {
        for look in [Look::Stock, Look::Current, Look::File("a.json".into())] {
            let saved = Saved {
                opened: vec![entry("a"), entry("b")],
                selected: Some("a".into()),
                look,
                show_hud: false,
                dance: Options {
                    style: Style::Flower,
                    cursor: Cursor::Rainbow,
                    size: 20.0,
                    length: 0.5,
                    tag: 3,
                    mirror: 8,
                },
                changes: Changes {
                    speed: 1.25,
                    pitch: 0.8,
                    mods: [Mod::Ghost, Mod::DoubleMirror].into_iter().collect(),
                    ..Changes::default()
                },
                settings: Settings::from_json(&json!({"volume": 0.5, "samples": 2})),
                maps_folder: Some("maps".into()),
                rule: Rule::Never,
                ranking: Ranking::Score,
                videos_folder: Some("videos".into()),
                ffmpeg: Some("ffmpeg.exe".into()),
                game: Some("rhythia.exe".into()),
            };
            assert_eq!(Saved::from_json(&saved.to_json()), saved);
        }
    }

    #[test]
    fn old_knockout_rules_are_forgotten() {
        for json in [
            Value::Null,
            json!({"knockout": "miss"}),
            json!({"knockout": "never"}),
        ] {
            let saved = Saved::from_json(&json);
            assert_eq!((saved.rule, saved.ranking), (Rule::MaxCombo, Ranking::Rp));
        }
    }

    #[test]
    fn opened_maps_are_listed_once_newest_first() {
        let mut saved = Saved::from_json(&Value::Null);
        for name in ["a", "b", "a"] {
            saved.add_opened(entry(name));
        }
        let names: Vec<_> = saved.opened.iter().map(|e| &*e.title).collect();
        assert_eq!(names, ["a", "b"]);
        for i in 0..50 {
            saved.add_opened(entry(&i.to_string()));
        }
        assert_eq!(saved.opened.len(), MAX_OPENED);
    }
}
