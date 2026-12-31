//! The game's settings, either its defaults or from one of its settings files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use glam::Vec3;
use serde_json::Value;

use super::GameFiles;

/// The name of the game's folder in the user's application data.
const DATA_FOLDER: &str = "CapoRhythia";

pub const DEFAULT_HIT_SOUND: &str = "Sounds/default_hits/creamy.mp3";

/// The settings that affect drawing. Colours are sRGB, and a few settings have
/// been converted to more convenient units.
#[derive(Debug, Clone)]
pub struct Profile {
    /// The folder the settings came from.
    folder: PathBuf,
    /// Settings that are in use but have no effect here yet.
    pub unsupported: Vec<&'static str>,

    pub camera_fov: f32,
    /// How far the camera moves for each unit the cursor does.
    pub parallax: f32,

    pub note_skin: String,
    pub note_scale: f32,
    pub note_opacity: f32,
    pub colour_set: String,
    /// How fast notes approach, in units per second.
    pub approach_rate: f32,
    pub spawn_distance: f32,
    /// The part of the approach that notes fade in over, from 0 to 1.
    pub fade_length: f32,
    /// Whether notes fade a bit before they arrive.
    pub half_ghost: bool,

    pub border_skin: String,
    pub border_colour: Vec3,
    pub border_opacity: f32,

    pub cursor: Cursor,
    pub trail: Option<Trail>,

    pub background_colour: Vec3,
    pub background_images: Vec<BackgroundImage>,
    pub rays: Option<Rays>,

    /// How far the panels tilt towards the camera, in radians.
    pub panel_angle: f32,
    pub panel_opacity: f32,
    /// How far the side panels are from the border, in the game's own units.
    pub panel_gap: f32,
    pub panel_background: Fill,
    pub font: String,
    pub text_colour: Vec3,
    pub value_size: f32,
    pub song_info: bool,
    pub progress_bar: Option<Fill>,
    pub health_bar: Option<Fill>,
    pub combo_text: ComboText,
    pub combo_ring: Option<Fill>,
    pub pauses: bool,
    pub grade: bool,
    pub accuracy: bool,
    pub score: bool,
    pub points: bool,
    pub misses: bool,
    pub notes: bool,

    /// What hits and misses sound like, or `None` if they are silent.
    pub hit_sound: Option<String>,
    pub miss_sound: Option<String>,
    /// How much of a combo has to be lost for a miss to make a sound.
    pub miss_sound_combo: usize,
    /// How loud these are compared to the song.
    pub hit_volume: f32,
}

#[derive(Debug, Clone)]
pub struct Cursor {
    pub skin: String,
    pub colour: Vec3,
    pub opacity: f32,
    pub scale: f32,
}

#[derive(Debug, Clone)]
pub struct Trail {
    pub skin: String,
    pub colour: Vec3,
    pub opacity: f32,
    pub fade_ms: f64,
    /// How far apart the images making it up are, relative to their size.
    pub spacing: f32,
    pub shrinks: bool,
}

#[derive(Debug, Clone)]
pub struct BackgroundImage {
    pub path: String,
    pub tint: Vec3,
    pub opacity: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Rays {
    pub colour: Vec3,
    pub opacity: f32,
    pub width: f32,
    /// How many there are, from 0 to 1.
    pub intensity: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Fill {
    pub colour: Vec3,
    pub opacity: f32,
}

/// The large combo in the playfield.
#[derive(Debug, Clone, Copy)]
pub struct ComboText {
    pub fill: Fill,
    pub size: f32,
    /// How far down the playfield it is, from 0 to 1.
    pub down: f32,
}

impl Profile {
    /// Loads the profile that is currently selected in the game.
    pub fn current() -> Result<Self> {
        let folder = data_folder().context("could not find the application data folder")?;
        let selected = read_json(&folder.join("framework.json"))
            .map(Settings)
            .map(|settings| settings.text("CurrentGameProfile", ""))
            .unwrap_or_default();
        let path = folder.join(selected);
        Self::load(&if path.is_file() {
            path
        } else {
            folder.join("config.json")
        })
        .context("could not load your current Rhythia settings")
    }

    pub fn load(path: &Path) -> Result<Self> {
        let settings = read_json(path)?;
        Ok(Self::new(
            path.parent().unwrap_or(Path::new("")),
            &Settings(settings),
        ))
    }

    /// Reads something that a setting names. That can be one of the game's own
    /// files, or a path to one of the player's.
    pub fn read(&self, files: &GameFiles, name: &str) -> Result<Vec<u8>> {
        if let Ok(bytes) = files.read(name) {
            return Ok(bytes.to_vec());
        }
        let mut path = PathBuf::from(name);
        if !path.is_file() {
            // Someone else's settings have paths that are only right on their
            // computer, but the files could be next to the settings.
            let relative = name
                .split_once(DATA_FOLDER)
                .map_or(name, |(_, relative)| relative)
                .trim_start_matches(['/', '\\']);
            path = self.folder.join(relative);
        }
        std::fs::read(&path).with_context(|| format!("could not read {name}"))
    }

    // Settings can be missing from the file, such as if it is from an older
    // version of the game. The defaults are the game's own, which were read from
    // its code, as even its config.json isn't always unmodified.
    fn new(folder: &Path, s: &Settings) -> Self {
        let cursor = Cursor {
            skin: s.text("CursorSkin", "Textures/Game/cursors/circle.png"),
            colour: s.colour("CursorColor", [255.0; 3]),
            opacity: s.number("CursorOpacity", 1.0),
            scale: s.number("CursorScale", 1.0),
        };
        let trail = s.flag("CursorTrailEnabled", false).then(|| {
            let inherits = s.flag("CursorTrailInheritFromCursor", true);
            Trail {
                skin: if inherits {
                    cursor.skin.clone()
                } else {
                    s.text("CursorTrailSkin", &cursor.skin)
                },
                colour: if inherits {
                    cursor.colour
                } else {
                    s.colour("CursorTrailColor", [255.0; 3])
                },
                opacity: s.number("CursorTrailOpacity", 0.9),
                fade_ms: f64::from(s.number("CursorTrailFadeTimeSeconds", 0.1)) * 1000.0,
                spacing: s.number("CursorTrailSpacingMultiplier", 0.4),
                shrinks: s.flag("CursorTrailShrinkOverTime", true),
            }
        });
        let fill = |colour: &str, default, opacity: &str, default_opacity| Fill {
            colour: s.colour(colour, default),
            opacity: s.number(opacity, default_opacity),
        };
        let bar = |name: &str, colour| {
            s.flag(&format!("{name}Enabled"), true).then(|| Fill {
                colour: s.colour(&format!("{name}Color"), colour),
                opacity: s.number(&format!("{name}Alpha"), 0.862_745_1),
            })
        };
        let background_images = match s.value("BackgroundImages") {
            Some(Value::Array(images)) => images
                .iter()
                .cloned()
                .map(Settings)
                .map(|image| BackgroundImage {
                    path: image.text("Path", ""),
                    tint: image.colour("Tint", [255.0; 3]),
                    opacity: image.number("TintOpacity", 1.0),
                })
                .collect(),
            _ => Vec::new(),
        };

        Self {
            folder: folder.to_owned(),
            unsupported: s.unsupported(),
            camera_fov: s.number("CameraFov", 70.0).to_radians(),
            parallax: s.number("Parallax", 5.0) / 40.0,
            note_skin: s.note_skin(),
            note_scale: s.number("NoteScale", 0.93),
            note_opacity: s.number("NoteOpacity", 1.0),
            colour_set: s.text("ColorSet", "Textures/Game/colorsets/Abyss.txt"),
            approach_rate: s.number("ApproachRate", 40.0).max(0.1),
            spawn_distance: s.number("SpawnDistance", 40.0).max(0.1),
            fade_length: s.number("FadeLength", 0.5),
            half_ghost: s.flag("HalfGhost", false),
            border_skin: s.text("BorderSkin", "Textures/Game/borders/border.png"),
            border_colour: s.colour("BorderColor", [255.0; 3]),
            border_opacity: s.number("BorderOpacity", 1.0),
            cursor,
            trail,
            background_colour: s.colour("Background", [0.0; 3]),
            background_images,
            rays: s.flag("BackgroundRaysEnabled", false).then(|| Rays {
                colour: s.colour("BackgroundAccent", [255.0; 3]),
                opacity: s.number("BackgroundRaysOpacity", 0.2),
                width: s.number("BackgroundRaysWidth", 12.0),
                intensity: s.number("BackgroundRaysIntensity", 0.4),
            }),
            panel_angle: s.number("PanelAngle", 0.03) * std::f32::consts::TAU,
            panel_opacity: s.number("PanelOpacity", 1.0),
            panel_gap: s.number("PanelGap", 30.0),
            panel_background: fill("PanelColor", [0.0; 3], "PanelBackgroundOpacity", 0.5),
            font: s.text("InterfaceFont", "Fonts/default2.ttf"),
            text_colour: s.colour("InterfaceTextColor", [255.0; 3]),
            value_size: s.number("InterfaceValuesFontSize", 1.0),
            song_info: s.flag("SongInfoEnabled", true),
            progress_bar: bar("SongProgressBar", [0.0; 3]),
            health_bar: bar("HealthBar", [0.0, 220.0, 80.0]),
            combo_text: ComboText {
                fill: fill(
                    "PlayfieldComboTextColor",
                    [255.0; 3],
                    "PlayfieldComboTextOpacity",
                    0.05,
                ),
                size: s.number("PlayfieldComboTextFontSize", 190.0),
                down: s.number("PlayfieldComboTextVerticalPositionPercent", 25.0) / 100.0,
            },
            combo_ring: s.flag("LeftPanelComboRingEnabled", true).then(|| {
                fill(
                    "ComboRingColor",
                    [0.0, 200.0, 200.0],
                    "ComboRingOpacity",
                    1.0,
                )
            }),
            pauses: s.flag("LeftPanelPausesEnabled", true),
            grade: s.flag("LeftPanelGradeEnabled", true),
            accuracy: s.flag("LeftPanelAccuracyEnabled", true),
            score: s.flag("RightPanelScoreEnabled", true),
            points: s.flag("RightPanelPointsEnabled", true),
            misses: s.flag("RightPanelMissesEnabled", true),
            notes: s.flag("RightPanelNotesEnabled", true),
            hit_sound: s.sound("HitSound", DEFAULT_HIT_SOUND),
            miss_sound: s.sound("MissSound", ""),
            miss_sound_combo: s.number("MissSoundComboThreshold", 5.0).max(0.0) as usize,
            hit_volume: s.hit_volume(),
        }
    }
}

/// Where the game keeps its settings and maps.
pub fn data_folder() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|path| PathBuf::from(path).join(DATA_FOLDER))
}

/// The game's defaults.
impl Default for Profile {
    fn default() -> Self {
        Self::new(Path::new(""), &Settings(Value::Null))
    }
}

fn is_model(skin: &str) -> bool {
    skin.to_ascii_lowercase().ends_with(".obj")
}

fn read_json(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| format!("{} is not a settings file", path.display()))
}

/// A settings file, where values are mostly like `{"Value": 1}`.
struct Settings(Value);

impl Settings {
    fn value(&self, name: &str) -> Option<&Value> {
        let value = self.0.get(name)?;
        Some(value.get("Value").unwrap_or(value))
    }

    fn number(&self, name: &str, default: f32) -> f32 {
        self.value(name)
            .and_then(Value::as_f64)
            .map_or(default, |value| value as f32)
    }

    fn flag(&self, name: &str, default: bool) -> bool {
        self.value(name).and_then(Value::as_bool).unwrap_or(default)
    }

    fn text(&self, name: &str, default: &str) -> String {
        let value = self.value(name).and_then(Value::as_str);
        value.unwrap_or(default).to_owned()
    }

    fn sound(&self, name: &str, default: &str) -> Option<String> {
        let sound = self.text(name, default);
        (!["", "none"].contains(&sound.trim())).then_some(sound)
    }

    /// Everything has a volume of its own in the game, up to 100. What matters
    /// here is how loud hits are next to the song.
    fn hit_volume(&self) -> f32 {
        /// With the song turned down a lot there would be nothing but hits.
        const LOUDEST: f32 = 4.0;
        let part = |name, default| (self.number(name, default) / 100.0).max(0.0);
        let hits = part("EffectsVolume", 50.0) * part("HitSoundVolume", 100.0);
        (hits / part("MusicVolume", 30.0).max(0.01)).min(LOUDEST)
    }

    /// Colours are three settings, with values up to 255.
    fn colour(&self, name: &str, default: [f32; 3]) -> Vec3 {
        let [r, g, b] = default;
        Vec3::new(
            self.number(&format!("{name}Red"), r),
            self.number(&format!("{name}Green"), g),
            self.number(&format!("{name}Blue"), b),
        ) / 255.0
    }

    /// 3D skins aren't supported, so the default is used instead of those.
    fn note_skin(&self) -> String {
        const DEFAULT: &str = "Textures/Game/notes/plane.png";
        let skin = self.text("NoteSkin", DEFAULT);
        if is_model(&skin) {
            DEFAULT.to_owned()
        } else {
            skin
        }
    }

    fn unsupported(&self) -> Vec<&'static str> {
        let differs =
            |name, default, supported: f32| (self.number(name, default) - supported).abs() > 1e-3;
        let on = |name| self.flag(name, false);
        let image_placement = match self.value("BackgroundImages") {
            Some(Value::Array(images)) => images.iter().cloned().map(Settings).any(|image| {
                image.number("Fit", 2.0) != 2.0
                    || image.number("Placement", 0.0) != 0.0
                    || image.number("Rotation", 0.0) != 0.0
                    || image.flag("FlipHorizontal", false)
                    || ["CenterX", "CenterY"]
                        .iter()
                        .any(|n| image.number(n, 0.5) != 0.5)
                    || ["ScaleX", "ScaleY"]
                        .iter()
                        .any(|n| image.number(n, 1.0) != 1.0)
            }),
            _ => false,
        };
        let text = |name| self.text(name, "none");
        [
            (is_model(&self.text("NoteSkin", "")), "3D note skin"),
            (on("BackgroundTunnelEnabled"), "tunnel background"),
            (on("BackgroundChevronEnabled"), "chevron background"),
            (on("BackgroundGridEnabled"), "grid background"),
            (on("BackgroundSineEnabled"), "sine background"),
            (
                on("BackgroundRaysEnabled") && differs("BackgroundRaysIntensity", 0.4, 0.13),
                "ray intensity",
            ),
            (on("BackgroundAccentFromHitNote"), "accent from hit notes"),
            (image_placement, "background image placement"),
            (on("BloomShaderEnabled"), "bloom"),
            (!["none", ""].contains(&&*text("HitEffect")), "hit effect"),
            (self.sound("FailSound", "").is_some(), "fail sound"),
            (on("PlayfieldGridEnabled"), "playfield grid"),
            (on("SpinCamera") || on("SpinBoundedCamera"), "spin camera"),
            (differs("GridParallax", 0.0, 0.0), "grid parallax"),
            (differs("CursorRotation", 0.0, 0.0), "cursor rotation"),
            (
                on("CursorTrailEnabled") && self.flag("CursorTrailGradientEnabled", true),
                "cursor trail gradient",
            ),
            (
                matches!(self.value("InterfaceLayout"), Some(Value::Array(a)) if !a.is_empty()),
                "custom interface layout",
            ),
        ]
        .into_iter()
        .filter_map(|(used, name)| used.then_some(name))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn profile(settings: Value) -> Profile {
        Profile::new(Path::new(""), &Settings(settings))
    }

    #[test]
    fn values_can_be_wrapped_or_missing() {
        let p = profile(json!({
            "NoteScale": {"Value": 0.5},
            "ApproachRate": 30,
            "CursorColorRed": {"Value": 51},
        }));
        assert_eq!((p.note_scale, p.approach_rate), (0.5, 30.0));
        assert_eq!(p.cursor.colour, Vec3::new(0.2, 1.0, 1.0));
        assert_eq!(p.border_colour, Vec3::ONE);
        assert_eq!(p.spawn_distance, 40.0);
        assert!(p.trail.is_none() && p.rays.is_none());
    }

    #[test]
    fn model_skins_are_replaced() {
        let p = profile(json!({"NoteSkin": "Textures/Game/notes/cube.obj"}));
        assert_eq!(p.note_skin, Profile::default().note_skin);
        assert!(p.unsupported.contains(&"3D note skin"));
    }

    #[test]
    fn trail_can_inherit_from_the_cursor() {
        let mut settings = json!({
            "CursorTrailEnabled": true,
            "CursorSkin": "a.png",
            "CursorTrailSkin": "b.png",
            "CursorColorRed": 0,
        });
        let trail = profile(settings.clone()).trail.unwrap();
        assert_eq!((&*trail.skin, trail.colour.x), ("a.png", 0.0));
        settings["CursorTrailInheritFromCursor"] = json!(false);
        let trail = profile(settings).trail.unwrap();
        assert_eq!((&*trail.skin, trail.colour.x), ("b.png", 1.0));
    }

    #[test]
    fn panels_have_the_defaults_of_the_game() {
        let p = Profile::default();
        assert_eq!((p.panel_gap, p.panel_background.opacity), (30.0, 0.5));
        assert!(p.pauses && p.score && p.points);
        assert_eq!((p.combo_text.size, p.combo_text.down), (190.0, 0.25));
        let ring = p.combo_ring.unwrap();
        assert_eq!((ring.colour.x, ring.opacity), (0.0, 1.0));
        let p = profile(json!({"LeftPanelComboRingEnabled": false, "PanelColorRed": 51}));
        assert!(p.combo_ring.is_none());
        assert_eq!(p.panel_background.colour, Vec3::new(0.2, 0.0, 0.0));
    }

    #[test]
    fn hits_are_as_loud_as_in_the_game() {
        let p = Profile::default();
        assert_eq!(p.hit_sound.as_deref(), Some(DEFAULT_HIT_SOUND));
        assert_eq!((p.miss_sound, p.miss_sound_combo), (None, 5));
        assert!((p.hit_volume - 0.5 / 0.3).abs() < 1e-3);
        let p = profile(json!({
            "HitSound": {"Value": ""},
            "MissSound": {"Value": "miss.wav"},
            "MusicVolume": {"Value": 80},
            "HitSoundVolume": {"Value": 40},
        }));
        assert_eq!((p.hit_sound, p.miss_sound), (None, Some("miss.wav".into())));
        assert!((p.hit_volume - 0.25).abs() < 1e-3);
        assert_eq!(profile(json!({"MusicVolume": 0})).hit_volume, 4.0);
    }

    #[test]
    fn unsupported_settings_are_listed_only_when_used() {
        assert_eq!(Profile::default().unsupported, [""; 0]);
        let on = json!({
            "BloomShaderEnabled": {"Value": true},
            "BackgroundImages": {"Value": [{"Fit": 1}]},
        });
        assert_eq!(
            profile(on).unsupported,
            ["background image placement", "bloom"]
        );
    }
}
