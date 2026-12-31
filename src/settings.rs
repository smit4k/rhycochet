//! Settings for the player's computer, rather than for how a map looks.

use std::ops::RangeInclusive;

use clap::ValueEnum;
use serde_json::{Value, json};

/// The sizes a map can be drawn at, other than that of the window.
pub const RESOLUTIONS: [[u32; 2]; 4] = [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]];
pub const FPS_LIMITS: [u32; 6] = [60, 120, 144, 165, 240, 360];
/// Not all of these work on every GPU.
pub const SAMPLES: [u32; 4] = [1, 2, 4, 8];
pub const VIDEO_FPS: [u32; 3] = [30, 60, 120];
pub const OFFSETS_MS: RangeInclusive<f32> = -250.0..=250.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub graphics: Graphics,
    pub audio: Audio,
    pub video: Video,
    /// Whether to show what is being watched on Discord.
    pub discord: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Graphics {
    /// `None` for the size of the window. Otherwise the picture is scaled to
    /// fit inside it.
    pub resolution: Option<[u32; 2]>,
    /// Whether to fill the screen while playing.
    pub fullscreen: bool,
    pub vsync: bool,
    pub fps_limit: Option<u32>,
    /// How many samples each pixel has, for smooth edges.
    pub samples: u32,
    pub show_fps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Audio {
    /// From 0 to 1.
    pub volume: f32,
    /// How loud hits are, where 1 is the same as in the game.
    pub hit_volume: f32,
    /// How much later to show everything, for when the sound is late.
    pub offset_ms: f32,
}

/// How to record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Video {
    pub resolution: [u32; 2],
    pub fps: u32,
    pub quality: Quality,
    pub encoder: Encoder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Quality {
    /// The smallest files
    Low,
    /// Hard to tell from the original
    #[default]
    Medium,
    /// The largest files
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Encoder {
    /// Works on every computer
    #[default]
    Cpu,
    /// Leaves the CPU free, if the GPU can do it
    Gpu,
}

/// What an option is called, both when saved and on the command line.
pub fn name(option: impl ValueEnum) -> String {
    let value = option.to_possible_value();
    value.map_or(String::new(), |value| value.get_name().to_owned())
}

/// What an option does.
pub fn help(option: impl ValueEnum) -> String {
    let value = option.to_possible_value();
    let help = value.and_then(|value| value.get_help().map(ToString::to_string));
    help.unwrap_or_default()
}

pub fn named<T: ValueEnum + Default>(json: &Value) -> T {
    let name = json.as_str().unwrap_or_default();
    T::from_str(name, true).unwrap_or_default()
}

impl Default for Settings {
    fn default() -> Self {
        Self::from_json(&Value::Null)
    }
}

impl Settings {
    /// Anything missing or that makes no sense is left at its default.
    pub fn from_json(json: &Value) -> Self {
        let flag = |name: &str, default| json[name].as_bool().unwrap_or(default);
        let integer = |name: &str| json[name].as_u64().and_then(|n| u32::try_from(n).ok());
        let number = |name: &str, range: RangeInclusive<f32>, default| {
            let number = json[name].as_f64().map(|number| number as f32);
            number.map_or(default, |number| number.clamp(*range.start(), *range.end()))
        };
        let resolution = |name: &str| {
            let height = integer(name);
            RESOLUTIONS.into_iter().find(|&[_, h]| Some(h) == height)
        };
        Self {
            graphics: Graphics {
                resolution: resolution("resolution"),
                fullscreen: flag("fullscreen", false),
                vsync: flag("vsync", true),
                fps_limit: integer("fps_limit").filter(|&limit| limit >= 10),
                samples: integer("samples")
                    .filter(|samples| SAMPLES.contains(samples))
                    .unwrap_or(4),
                show_fps: flag("show_fps", false),
            },
            audio: Audio {
                volume: number("volume", 0.0..=1.0, 1.0),
                hit_volume: number("hit_volume", 0.0..=1.0, 1.0),
                offset_ms: number("offset_ms", OFFSETS_MS, 0.0),
            },
            video: Video {
                resolution: resolution("video_resolution").unwrap_or([1920, 1080]),
                fps: integer("video_fps")
                    .filter(|fps| VIDEO_FPS.contains(fps))
                    .unwrap_or(60),
                quality: named(&json["video_quality"]),
                encoder: named(&json["video_encoder"]),
            },
            discord: flag("discord", true),
        }
    }

    pub fn to_json(self) -> Value {
        let Self {
            graphics,
            audio,
            video,
            discord,
        } = self;
        json!({
            "resolution": graphics.resolution.map(|[_, height]| height),
            "fullscreen": graphics.fullscreen,
            "vsync": graphics.vsync,
            "fps_limit": graphics.fps_limit,
            "samples": graphics.samples,
            "show_fps": graphics.show_fps,
            "volume": audio.volume,
            "hit_volume": audio.hit_volume,
            "offset_ms": audio.offset_ms,
            "video_resolution": video.resolution[1],
            "video_fps": video.fps,
            "video_quality": name(video.quality),
            "video_encoder": name(video.encoder),
            "discord": discord,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_being_saved() {
        let settings = Settings {
            graphics: Graphics {
                resolution: Some([2560, 1440]),
                fullscreen: true,
                vsync: false,
                fps_limit: Some(240),
                samples: 8,
                show_fps: true,
            },
            audio: Audio {
                volume: 0.5,
                hit_volume: 0.25,
                offset_ms: -35.0,
            },
            video: Video {
                resolution: [3840, 2160],
                fps: 120,
                quality: Quality::Low,
                encoder: Encoder::Gpu,
            },
            discord: false,
        };
        assert_eq!(Settings::from_json(&settings.to_json()), settings);
        let default = Settings::default();
        assert_eq!(Settings::from_json(&default.to_json()), default);
    }

    #[test]
    fn nonsense_is_ignored() {
        let json = json!({
            "resolution": 7, "fps_limit": 0, "samples": 3, "vsync": "no",
            "volume": 9.0, "offset_ms": -1e9,
        });
        let mut settings = Settings::from_json(&json);
        assert_eq!(settings.audio.volume, 1.0);
        assert_eq!(settings.audio.offset_ms, -250.0);
        settings.audio.offset_ms = 0.0;
        assert_eq!(settings, Settings::default());
    }
}
