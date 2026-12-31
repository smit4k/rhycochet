//! What can be chosen for a map, and what each of those can be.

use std::path::{Path, PathBuf};

use clap::ValueEnum;

use crate::changes::{Changes, Mod, SPEEDS, format_length, format_time, parse_speed, parse_time};
use crate::dance::{Cursor, MAX_CURSORS, Options, Style};
use crate::game::Profile;
use crate::launcher::saved::{LENGTHS, SIZES, Saved};
use crate::launcher::{Look, title};
use crate::record;
use crate::settings::{Encoder, Quality, RESOLUTIONS, VIDEO_FPS, Video, help};

/// How far the arrow keys move a time.
const TIME_STEP_MS: u32 = 5000;

/// Everything that has been chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    pub dance: Options,
    pub changes: Changes,
    pub look: Look,
    pub show_hud: bool,
    pub video: Video,
    /// What to call the video, if not after the map.
    pub output: Option<String>,
}

impl Values {
    pub fn from_saved(saved: &Saved) -> Self {
        Self {
            dance: saved.dance,
            changes: saved.changes,
            look: saved.look.clone(),
            show_hud: saved.show_hud,
            video: saved.settings.video,
            output: None,
        }
    }

    pub fn save_to(&self, saved: &mut Saved) {
        saved.dance = self.dance;
        saved.changes = self.changes;
        saved.look = self.look.clone();
        saved.show_hud = self.show_hud;
        saved.settings.video = self.video;
    }

    /// Forgets what was only for one map.
    pub fn reset_map(&mut self) {
        self.changes.start_ms = 0;
        self.changes.end_ms = None;
        self.output = None;
    }

    /// Where to save the video. Something could be there already if its name
    /// was chosen.
    pub fn output_path(&self, folder: &Path, title: &str) -> PathBuf {
        let Some(name) = &self.output else {
            return record::output_in(folder, title);
        };
        // This is only the name if that is a whole path.
        let path = folder.join(name);
        match path.extension() {
            Some(extension) if extension.eq_ignore_ascii_case("mp4") => path,
            _ => {
                let mut path = path.into_os_string();
                path.push(".mp4");
                path.into()
            }
        }
    }
}

/// One of several that can be chosen from a list.
#[derive(Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    pub help: String,
    pub chosen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Dance,
    Cursor,
    Size,
    Trail,
    Tag,
    Mirror,
    Speed,
    Pitch,
    Mods,
    Start,
    End,
    Look,
    Hud,
    Resolution,
    Fps,
    Quality,
    Encoder,
    Output,
}

/// How a field is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// By choosing one from a list.
    List,
    /// By choosing any number from a list.
    Several,
    /// By moving it up or down, or typing it.
    Number,
    Switch,
    Text,
}

/// Where to go in the list of looks to choose a file.
pub const LOOK_FILE: usize = 2;

impl Field {
    /// Those that can be changed. There are more for recording.
    pub fn all(values: &Values, is_video: bool) -> Vec<Self> {
        let mut fields = vec![Self::Dance, Self::Cursor];
        // The game's own settings decide these for its cursor.
        if values.dance.cursor != Cursor::Rhythia {
            fields.extend([Self::Size, Self::Trail]);
        }
        fields.extend([
            Self::Tag,
            Self::Mirror,
            Self::Speed,
            Self::Pitch,
            Self::Mods,
            Self::Start,
            Self::End,
            Self::Look,
            Self::Hud,
        ]);
        if is_video {
            fields.extend([
                Self::Resolution,
                Self::Fps,
                Self::Quality,
                Self::Encoder,
                Self::Output,
            ]);
        }
        fields
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dance => "Dance",
            Self::Cursor => "Cursor",
            Self::Size => "Size",
            Self::Trail => "Trail",
            Self::Tag => "Tag",
            Self::Mirror => "Mirror",
            Self::Speed => "Speed",
            Self::Pitch => "Pitch",
            Self::Mods => "Mods",
            Self::Start => "Start",
            Self::End => "End",
            Self::Look => "Skin",
            Self::Hud => "HUD",
            Self::Resolution => "Resolution",
            Self::Fps => "FPS",
            Self::Quality => "Quality",
            Self::Encoder => "Encoder",
            Self::Output => "Save as",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Dance
            | Self::Cursor
            | Self::Look
            | Self::Resolution
            | Self::Fps
            | Self::Quality
            | Self::Encoder => Kind::List,
            Self::Mods => Kind::Several,
            Self::Size
            | Self::Trail
            | Self::Tag
            | Self::Mirror
            | Self::Speed
            | Self::Pitch
            | Self::Start
            | Self::End => Kind::Number,
            Self::Hud => Kind::Switch,
            Self::Output => Kind::Text,
        }
    }

    /// Explains it, or what is chosen for it.
    pub fn help(self, values: &Values) -> String {
        match self {
            Self::Dance => help(values.dance.style),
            Self::Cursor => help(values.dance.cursor),
            Self::Quality => help(values.video.quality),
            Self::Encoder => help(values.video.encoder),
            Self::Size => "How big the cursor is".to_owned(),
            Self::Trail => "How long the trail is compared to normal".to_owned(),
            Self::Tag => "How many cursors take turns to play the notes".to_owned(),
            Self::Mirror => "How many times to repeat everything in a circle".to_owned(),
            Self::Speed => "How fast the map is".to_owned(),
            Self::Pitch => "How high the song sounds. The speed doesn't change this".to_owned(),
            Self::Start => "Where in the song to start".to_owned(),
            Self::End => "Where in the song to end".to_owned(),
            Self::Hud => "What is around the playfield".to_owned(),
            Self::Mods | Self::Look | Self::Resolution | Self::Fps | Self::Output => String::new(),
        }
    }

    /// What there is to choose from, if it is a list.
    pub fn choices(self, values: &Values) -> Vec<Choice> {
        let plain = |name: String, chosen| Choice {
            name,
            help: String::new(),
            chosen,
        };
        match self {
            Self::Dance => variants(|style: Style| style == values.dance.style),
            Self::Cursor => variants(|cursor: Cursor| cursor == values.dance.cursor),
            Self::Mods => variants(|option: Mod| values.changes.mods.has(option)),
            Self::Quality => variants(|quality: Quality| quality == values.video.quality),
            Self::Encoder => {
                let mut choices = variants(|encoder: Encoder| encoder == values.video.encoder);
                for choice in &mut choices {
                    choice.name = choice.name.to_uppercase();
                }
                choices
            }
            Self::Look => vec![
                plain("Rhythia's defaults".to_owned(), values.look == Look::Stock),
                plain(
                    "Your Rhythia settings".to_owned(),
                    values.look == Look::Current,
                ),
                Choice {
                    name: "File…".to_owned(),
                    help: "A skin (.rhs) or settings file (.json)".to_owned(),
                    chosen: matches!(values.look, Look::File(_)),
                },
            ],
            Self::Resolution => {
                let all = RESOLUTIONS.into_iter();
                let all = all.map(|size| plain(name_size(size), size == values.video.resolution));
                all.collect()
            }
            Self::Fps => {
                let all = VIDEO_FPS.into_iter();
                let all = all.map(|fps| plain(fps.to_string(), fps == values.video.fps));
                all.collect()
            }
            _ => Vec::new(),
        }
    }

    /// Chooses one from the list, or turns it on or off if there can be several.
    /// Files have to be entered instead.
    pub fn choose(self, values: &mut Values, i: usize) -> Result<(), String> {
        match self {
            Self::Dance => set_variant(&mut values.dance.style, i),
            Self::Cursor => set_variant(&mut values.dance.cursor, i),
            Self::Quality => set_variant(&mut values.video.quality, i),
            Self::Encoder => set_variant(&mut values.video.encoder, i),
            Self::Mods => {
                if let Some(&option) = Mod::value_variants().get(i) {
                    values.changes.mods.toggle(option);
                }
            }
            Self::Look if i == 0 => values.look = Look::Stock,
            Self::Look if i != LOOK_FILE => {
                Profile::current().map_err(|error| format!("{error:#}"))?;
                values.look = Look::Current;
            }
            Self::Resolution => {
                values.video.resolution = RESOLUTIONS.get(i).copied().unwrap_or(RESOLUTIONS[0]);
            }
            Self::Fps => values.video.fps = VIDEO_FPS.get(i).copied().unwrap_or(VIDEO_FPS[0]),
            _ => {}
        }
        Ok(())
    }

    /// `default_name` is what the video is called if nothing else was chosen.
    pub fn value(self, values: &Values, default_name: &str) -> String {
        let changes = &values.changes;
        match self {
            Self::Dance => title(values.dance.style),
            Self::Cursor => title(values.dance.cursor),
            Self::Size => format!("{:.1}", values.dance.size),
            Self::Trail => format!("{:.1}×", values.dance.length),
            Self::Tag => values.dance.tag.to_string(),
            Self::Mirror => values.dance.mirror.to_string(),
            Self::Speed => format!("{:.2}×", changes.speed),
            Self::Pitch => format!("{:.2}×", changes.pitch),
            Self::Mods => {
                let names: Vec<_> = changes.mods.iter().map(title).collect();
                if names.is_empty() {
                    "None".to_owned()
                } else {
                    names.join(", ")
                }
            }
            Self::Start => format_time(changes.start_ms),
            Self::End => changes
                .end_ms
                .map_or("End of the song".to_owned(), format_time),
            Self::Look => match &values.look {
                Look::Stock => "Rhythia's defaults".to_owned(),
                Look::Current => "Your Rhythia settings".to_owned(),
                Look::File(path) => path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
            },
            Self::Hud => if values.show_hud { "Shown" } else { "Hidden" }.to_owned(),
            Self::Resolution => name_size(values.video.resolution),
            Self::Fps => values.video.fps.to_string(),
            Self::Quality => title(values.video.quality),
            Self::Encoder => title(values.video.encoder).to_uppercase(),
            Self::Output => values
                .output
                .clone()
                .unwrap_or_else(|| default_name.to_owned()),
        }
    }

    /// What typing starts with, which [`Self::enter`] reads the same.
    pub fn text(self, values: &Values, default_name: &str) -> String {
        match (self, &values.look) {
            (Self::Look, Look::File(path)) => path.to_string_lossy().into_owned(),
            (Self::Look, _) => String::new(),
            (Self::End, _) if values.changes.end_ms.is_none() => String::new(),
            _ => self
                .value(values, default_name)
                .trim_end_matches('×')
                .to_owned(),
        }
    }

    /// Changes it to what was typed. Nothing resets it.
    pub fn enter(self, values: &mut Values, text: &str, length_ms: u32) -> Result<(), String> {
        let text = text.trim().trim_matches('"').trim_end_matches('×').trim();
        if text.is_empty() {
            self.reset(values);
            return Ok(());
        }
        let number = |range: std::ops::Range<f32>| {
            let number = text.parse().ok();
            let number = number.filter(|number| (range.start..=range.end).contains(number));
            number.ok_or_else(|| format!("it has to be from {} to {}", range.start, range.end))
        };
        let cursors = || {
            let count = text.parse().ok();
            let count = count.filter(|count| (1..=MAX_CURSORS).contains(count));
            count.ok_or_else(|| format!("it has to be from 1 to {MAX_CURSORS}"))
        };
        match self {
            Self::Size => values.dance.size = number(SIZES)?,
            Self::Trail => values.dance.length = number(LENGTHS)?,
            Self::Tag => values.dance.tag = cursors()?,
            Self::Mirror => values.dance.mirror = cursors()?,
            Self::Speed => values.changes.speed = parse_speed(text)?,
            Self::Pitch => values.changes.pitch = parse_speed(text)?,
            Self::Start | Self::End => {
                let time = parse_time(text)?;
                let mut changes = values.changes;
                match self {
                    Self::Start => changes.start_ms = time,
                    _ => changes.end_ms = Some(time),
                }
                let checked = changes.check(length_ms.into());
                checked.map_err(|error| error.to_string())?;
                values.changes = changes;
            }
            Self::Look => {
                let path = PathBuf::from(text);
                let path = std::path::absolute(&path).unwrap_or(path);
                Profile::load(&path).map_err(|error| format!("{error:#}"))?;
                values.look = Look::File(path);
            }
            Self::Output => values.output = Some(text.to_owned()),
            _ => {}
        }
        Ok(())
    }

    /// Moves it to the next or previous, if there is one.
    pub fn step(self, values: &mut Values, up: bool, length_ms: u32) {
        let count = |count: usize| if up { count + 1 } else { count - 1 }.clamp(1, MAX_CURSORS);
        match self {
            Self::Size => values.dance.size = step(values.dance.size, 1.0, up, SIZES),
            Self::Trail => values.dance.length = step(values.dance.length, 10.0, up, LENGTHS),
            Self::Tag => values.dance.tag = count(values.dance.tag),
            Self::Mirror => values.dance.mirror = count(values.dance.mirror),
            Self::Speed | Self::Pitch => {
                let speed = match self {
                    Self::Speed => &mut values.changes.speed,
                    _ => &mut values.changes.pitch,
                };
                *speed = step(*speed, 20.0, up, *SPEEDS.start()..*SPEEDS.end());
            }
            Self::Start | Self::End => {
                let mut changes = values.changes;
                if self == Self::Start {
                    changes.start_ms = step_time(changes.start_ms, up);
                } else {
                    let end_ms = changes.end_ms.unwrap_or(length_ms);
                    let end_ms = step_time(end_ms, up);
                    changes.end_ms = (end_ms < length_ms).then_some(end_ms);
                }
                if changes.check(length_ms.into()).is_ok() {
                    values.changes = changes;
                }
            }
            Self::Hud => values.show_hud = !values.show_hud,
            // A file can't be guessed.
            Self::Look | Self::Mods | Self::Output => {}
            Self::Dance
            | Self::Cursor
            | Self::Resolution
            | Self::Fps
            | Self::Quality
            | Self::Encoder => {
                let choices = self.choices(values);
                let chosen = choices.iter().position(|choice| choice.chosen);
                let next = match chosen {
                    Some(i) if up => (i + 1) % choices.len(),
                    Some(i) => (i + choices.len() - 1) % choices.len(),
                    None => 0,
                };
                // Only looks can fail.
                let _ = self.choose(values, next);
            }
        }
    }

    pub fn reset(self, values: &mut Values) {
        let (dance, changes) = (Options::default(), Changes::default());
        let video = crate::settings::Settings::default().video;
        match self {
            Self::Dance => values.dance.style = dance.style,
            Self::Cursor => values.dance.cursor = dance.cursor,
            Self::Size => values.dance.size = dance.size,
            Self::Trail => values.dance.length = dance.length,
            Self::Tag => values.dance.tag = dance.tag,
            Self::Mirror => values.dance.mirror = dance.mirror,
            Self::Speed => values.changes.speed = changes.speed,
            Self::Pitch => values.changes.pitch = changes.pitch,
            Self::Mods => values.changes.mods = changes.mods,
            Self::Start => values.changes.start_ms = changes.start_ms,
            Self::End => values.changes.end_ms = changes.end_ms,
            Self::Look => values.look = Look::default(),
            Self::Hud => values.show_hud = true,
            Self::Resolution => values.video.resolution = video.resolution,
            Self::Fps => values.video.fps = video.fps,
            Self::Quality => values.video.quality = video.quality,
            Self::Encoder => values.video.encoder = video.encoder,
            Self::Output => values.output = None,
        }
    }
}

fn name_size([width, height]: [u32; 2]) -> String {
    format!("{width}×{height}")
}

fn variants<T: ValueEnum + Copy>(is_chosen: impl Fn(T) -> bool) -> Vec<Choice> {
    let all = T::value_variants().iter().map(|&option| Choice {
        name: title(option),
        help: help(option),
        chosen: is_chosen(option),
    });
    all.collect()
}

fn set_variant<T: ValueEnum + Copy>(value: &mut T, i: usize) {
    if let Some(&option) = T::value_variants().get(i) {
        *value = option;
    }
}

/// Goes to the next multiple of a step, of which there are `per_unit` in 1.
fn step(value: f32, per_unit: f32, up: bool, range: std::ops::Range<f32>) -> f32 {
    // It could be a tiny bit off from one already.
    const NEAR: f32 = 1e-3;
    let steps = value * per_unit;
    let steps = if up {
        (steps + NEAR).floor() + 1.0
    } else {
        (steps - NEAR).ceil() - 1.0
    };
    (steps / per_unit).clamp(range.start, range.end)
}

fn step_time(ms: u32, up: bool) -> u32 {
    if up {
        (ms / TIME_STEP_MS + 1) * TIME_STEP_MS
    } else {
        ms.saturating_sub(1) / TIME_STEP_MS * TIME_STEP_MS
    }
}

/// How long a map is with the changes, for showing next to its title.
pub fn describe_length(changes: &Changes, length_ms: u32) -> String {
    let end_ms = changes.end_ms.unwrap_or(length_ms).min(length_ms);
    let played_ms = changes.played_ms(end_ms.into()).max(0.0);
    format_length(played_ms as u32)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    const LENGTH_MS: u32 = 92_000;

    pub fn values() -> Values {
        Values::from_saved(&Saved::from_json(&Value::Null))
    }

    #[test]
    fn steps_are_round_and_stay_in_range() {
        let speeds = 0.5..2.0;
        assert_eq!(step(1.0, 20.0, true, speeds.clone()), 1.05);
        assert_eq!(step(1.25, 20.0, false, speeds.clone()), 1.2);
        assert_eq!(step(1.33, 20.0, true, speeds.clone()), 1.35);
        assert_eq!(step(1.33, 20.0, false, speeds.clone()), 1.3);
        assert_eq!(step(2.0, 20.0, true, speeds.clone()), 2.0);
        assert_eq!(step(0.5, 20.0, false, speeds), 0.5);
        let mut values = values();
        Field::Tag.step(&mut values, false, LENGTH_MS);
        assert_eq!(values.dance.tag, 1);
        for _ in 0..20 {
            Field::Tag.step(&mut values, true, LENGTH_MS);
        }
        assert_eq!(values.dance.tag, MAX_CURSORS);
    }

    #[test]
    fn times_stay_in_the_song() {
        let mut values = values();
        Field::Start.step(&mut values, false, LENGTH_MS);
        assert_eq!(values.changes.start_ms, 0);
        Field::End.step(&mut values, false, LENGTH_MS);
        assert_eq!(values.changes.end_ms, Some(90_000));
        Field::End.step(&mut values, true, LENGTH_MS);
        assert_eq!(values.changes.end_ms, None);
        assert!(Field::Start.enter(&mut values, "2:00", LENGTH_MS).is_err());
        assert_eq!(Field::Start.enter(&mut values, "1:00", LENGTH_MS), Ok(()));
        assert!(Field::End.enter(&mut values, "0:30", LENGTH_MS).is_err());
        assert_eq!(values.changes.start_ms, 60_000);
        assert_eq!(values.changes.end_ms, None);
        // An empty part can't be reached with the arrow keys either.
        for _ in 0..50 {
            Field::End.step(&mut values, false, LENGTH_MS);
        }
        assert_eq!(values.changes.end_ms, Some(65_000));
    }

    #[test]
    fn what_typing_starts_with_changes_nothing() {
        let mut values = values();
        values.changes.speed = 1.25;
        values.changes.start_ms = 1500;
        values.dance.tag = 3;
        let before = values.clone();
        for field in Field::all(&values, false) {
            if field.kind() == Kind::Number {
                let text = field.text(&values, "");
                assert_eq!(field.enter(&mut values, &text, LENGTH_MS), Ok(()));
            }
        }
        assert_eq!(values, before);
    }

    #[test]
    fn wrong_values_are_refused() {
        let mut values = values();
        for (field, text) in [
            (Field::Speed, "3"),
            (Field::Tag, "9"),
            (Field::Tag, "1.5"),
            (Field::Size, "nan"),
            (Field::Start, "soon"),
            (Field::Look, "no such file.rhs"),
        ] {
            assert!(field.enter(&mut values, text, LENGTH_MS).is_err(), "{text}");
        }
        assert_eq!(values, super::tests::values());
    }

    #[test]
    fn lists_have_one_chosen() {
        let mut values = values();
        for field in Field::all(&values, true) {
            if field.kind() == Kind::List {
                let chosen = |values: &Values| {
                    let choices = field.choices(values);
                    let chosen = choices.iter().filter(|choice| choice.chosen);
                    chosen.map(|choice| choice.name.clone()).collect::<Vec<_>>()
                };
                assert_eq!(chosen(&values).len(), 1, "{field:?}");
                assert_eq!(chosen(&values), [field.value(&values, "")]);
                let first = chosen(&values);
                for _ in 0..field.choices(&values).len() {
                    field.step(&mut values, true, LENGTH_MS);
                }
                assert_eq!(chosen(&values), first);
            }
        }
    }

    #[test]
    fn videos_are_named() {
        let mut values = values();
        let folder = std::path::absolute("videos").unwrap();
        let mut path = |name: &str| {
            Field::Output.enter(&mut values, name, LENGTH_MS).unwrap();
            values.output_path(&folder, "Title")
        };
        assert_eq!(path("a"), folder.join("a.mp4"));
        assert_eq!(path("a.MP4"), folder.join("a.MP4"));
        assert_eq!(path("feat. b"), folder.join("feat. b.mp4"));
        assert_eq!(path(""), folder.join("Title.mp4"));
        let other = std::path::absolute("other/c.mp4").unwrap();
        assert_eq!(path(&format!("\"{}\"", other.display())), other);
    }
}
