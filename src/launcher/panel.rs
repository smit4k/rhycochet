//! The settings, which are shown on top of everything else.

use clap::ValueEnum;
use glam::Vec2;

use super::view::approach;
use super::widgets::{SMALL, SWITCH_WIDTH, segments, slider, switch, text_button};
use super::{Action, Launcher, Pick};
use crate::settings::{
    Audio, Encoder, FPS_LIMITS, Graphics, OFFSETS_MS, Quality, RESOLUTIONS, SAMPLES, Settings,
    VIDEO_FPS, Video,
};
use crate::ui::theme::{BACKGROUND, BORDER, FAINT, HOVER, MUTED, PANEL, SEGMENT, TEXT};
use crate::ui::{Align, Rect, Style, Ui, Weight};

const SIZE: Vec2 = Vec2::new(680.0, 376.0);
const TABS_WIDTH: f32 = 148.0;
const TOP: f32 = 56.0;
const ROW_HEIGHT: f32 = 48.0;
const PADDING: f32 = 20.0;
const SLIDER_WIDTH: f32 = 200.0;
/// Every value of the offset is a multiple of this.
const OFFSET_STEP_MS: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Graphics,
    Audio,
    Recording,
    Folders,
    Discord,
}

/// Where each switch is, from 0 for off to 1 for on.
pub struct Switches([f32; 4]);

/// Which of them isn't on the graphics page.
const DISCORD_SWITCH: usize = 3;

impl Switches {
    pub fn new(settings: &Settings) -> Self {
        let graphics = &settings.graphics;
        let on = [
            graphics.fullscreen,
            graphics.vsync,
            graphics.show_fps,
            settings.discord,
        ];
        Self(on.map(f32::from))
    }
}

impl Launcher {
    pub(super) fn view_settings(
        &mut self,
        ui: &mut Ui,
        window: Vec2,
        tab: Tab,
        seconds: f32,
    ) -> Option<Action> {
        ui.fill(
            Rect::new(0.0, 0.0, window.x, window.y),
            0.0,
            BACKGROUND.with_w(0.7),
        );
        let corner = ((window - SIZE) / 2.0).round();
        let panel = Rect::new(corner.x, corner.y, SIZE.x, SIZE.y);
        ui.fill(panel, 10.0, PANEL);
        ui.outline(panel, 10.0, SEGMENT);
        let line = Rect::new(corner.x + TABS_WIDTH, corner.y + 1.0, 1.0, SIZE.y - 2.0);
        ui.fill(line, 0.0, BORDER);

        let heading = Style::new(15.0, Weight::SemiBold, TEXT);
        let left = corner.x + PADDING;
        let y = corner.y + 28.0;
        ui.text("Settings", left, y, Align::Left, TABS_WIDTH, heading);
        for (i, (option, name)) in [
            (Tab::Graphics, "Graphics"),
            (Tab::Audio, "Audio"),
            (Tab::Recording, "Recording"),
            (Tab::Folders, "Folders"),
            (Tab::Discord, "Discord"),
        ]
        .into_iter()
        .enumerate()
        {
            let top = corner.y + TOP + i as f32 * 32.0;
            let row = Rect::new(corner.x + 10.0, top, TABS_WIDTH - 20.0, 30.0);
            let response = ui.button(row, row);
            let bright = option == tab || response.hovered || response.pressed;
            if option == tab {
                ui.fill(row, 6.0, SEGMENT);
            } else if bright {
                ui.fill(row, 6.0, HOVER);
            }
            let style = Style {
                colour: if bright { TEXT } else { MUTED },
                ..SMALL
            };
            let y = row.centre().y;
            ui.text(name, left, y, Align::Left, TABS_WIDTH, style);
            if response.clicked {
                self.tab = Some(option);
            }
        }

        let content = Rect {
            min: Vec2::new(line.max.x + PADDING, corner.y),
            max: Vec2::new(panel.max.x - PADDING, panel.max.y),
        };
        let settings = self.saved.settings;
        let mut changed = settings;
        let mut action = None;
        match tab {
            Tab::Graphics => self.view_graphics(ui, content, &mut changed.graphics, seconds),
            Tab::Audio => view_audio(ui, content, &mut changed.audio),
            Tab::Recording => action = self.view_video(ui, content, &mut changed.video),
            Tab::Folders => action = self.view_folders(ui, content),
            Tab::Discord => {
                let name = "Rich Presence";
                let help = "Show what you're watching on your profile";
                let y = label(ui, content, 0, name, help);
                let on = &mut changed.discord;
                self.view_switch(ui, content, y, DISCORD_SWITCH, on, seconds);
            }
        }
        // Only what is on this page goes back to its default.
        let mut default = settings;
        match tab {
            Tab::Graphics => default.graphics = Settings::default().graphics,
            Tab::Audio => default.audio = Settings::default().audio,
            Tab::Recording => default.video = Settings::default().video,
            Tab::Folders => {}
            Tab::Discord => default.discord = Settings::default().discord,
        }
        if settings != default && text_button(ui, "Use defaults", left, panel.max.y - 26.0) {
            changed = default;
        }
        if changed != settings {
            action = Some(Action::SetSettings(changed));
        }

        let x = content.max.x - ui.width("Close", SMALL);
        let close = text_button(ui, "Close", x, y);
        let outside = |ends: [Vec2; 2]| ends.into_iter().all(|end| !panel.contains(end));
        if close || ui.mouse.click.is_some_and(outside) {
            self.tab = None;
        }
        action
    }

    fn view_graphics(&mut self, ui: &mut Ui, area: Rect, graphics: &mut Graphics, seconds: f32) {
        let right = area.max.x;
        let y = label(ui, area, 0, "Resolution", "Scaled to fit the window");
        let mut names = vec!["Window".to_owned()];
        names.extend(RESOLUTIONS.map(resolution_name));
        let chosen = match graphics.resolution {
            None => Some(0),
            chosen => {
                let mut all = RESOLUTIONS.iter();
                all.position(|&size| Some(size) == chosen).map(|i| i + 1)
            }
        };
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            graphics.resolution = i.checked_sub(1).map(|i| RESOLUTIONS[i]);
        }

        let y = label(ui, area, 1, "FPS limit", "Only while playing");
        let mut names = vec!["None".to_owned()];
        names.extend(FPS_LIMITS.map(|limit| limit.to_string()));
        let chosen = match graphics.fps_limit {
            None => Some(0),
            Some(limit) => {
                let mut all = FPS_LIMITS.iter();
                all.position(|&other| other == limit).map(|i| i + 1)
            }
        };
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            graphics.fps_limit = i.checked_sub(1).map(|i| FPS_LIMITS[i]);
        }

        let y = label(ui, area, 2, "Anti-aliasing", "Smooths edges (MSAA)");
        let usable = |samples: &u32| self.sample_counts.contains(samples);
        let usable: Vec<_> = SAMPLES.into_iter().filter(usable).collect();
        let names = usable.iter().map(|samples| match samples {
            1 => "Off".to_owned(),
            _ => format!("{samples}×"),
        });
        let names: Vec<_> = names.collect();
        let mut all = usable.iter();
        let chosen = all.rposition(|&samples| samples <= graphics.samples);
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            graphics.samples = usable[i];
        }

        for (i, (name, help, on)) in [
            (
                "Fullscreen",
                "Fill the screen while playing. F11 also works",
                &mut graphics.fullscreen,
            ),
            (
                "Vertical sync",
                "Match the screen's refresh rate, so there is no tearing",
                &mut graphics.vsync,
            ),
            (
                "Show FPS",
                "Also shows how long each frame takes to prepare",
                &mut graphics.show_fps,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let row = i + 3;
            let y = label(ui, area, row, name, help);
            self.view_switch(ui, area, y, i, on, seconds);
        }
    }

    /// Adds a switch to the row whose middle is at `y`.
    fn view_switch(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        y: f32,
        index: usize,
        on: &mut bool,
        seconds: f32,
    ) {
        let whole = Rect::new(area.min.x, y - 22.0, area.size().x, 44.0);
        if ui.button(whole, whole).clicked {
            *on = !*on;
        }
        let position = &mut self.animation.switches.0[index];
        approach(position, f32::from(*on), seconds);
        switch(ui, area.max.x - SWITCH_WIDTH, y, *position);
    }

    fn view_video(&self, ui: &mut Ui, area: Rect, video: &mut Video) -> Option<Action> {
        let right = area.max.x;
        let y = label(ui, area, 0, "Resolution", "");
        let names = RESOLUTIONS.map(resolution_name);
        let chosen = RESOLUTIONS.iter().position(|&r| r == video.resolution);
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            video.resolution = RESOLUTIONS[i];
        }
        let y = label(ui, area, 1, "Frames per second", "");
        let names = VIDEO_FPS.map(|fps| fps.to_string());
        let chosen = VIDEO_FPS.iter().position(|&fps| fps == video.fps);
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            video.fps = VIDEO_FPS[i];
        }
        let y = label(ui, area, 2, "Quality", "Higher makes larger files");
        let all = Quality::value_variants();
        let names = ["Low", "Medium", "High"].map(str::to_owned);
        let chosen = all.iter().position(|&quality| quality == video.quality);
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            video.quality = all[i];
        }
        let help = "CPU works everywhere. GPU leaves the CPU free";
        let y = label(ui, area, 3, "Encoder", help);
        let all = Encoder::value_variants();
        let names = ["CPU", "GPU"].map(str::to_owned);
        let chosen = all.iter().position(|&encoder| encoder == video.encoder);
        if let Some(i) = segments(ui, right, y, &names, chosen) {
            video.encoder = all[i];
        }

        let mut action = None;
        let folder = self.saved.videos_folder();
        let y = label(ui, area, 4, "Save to", &folder.to_string_lossy());
        let mut x = right - ui.width("Change…", SMALL);
        if text_button(ui, "Change…", x, y) {
            action = Some(Action::Pick(Pick::VideosFolder));
        }
        if self.saved.videos_folder.is_some() {
            x -= ui.width("Reset", SMALL) + 16.0;
            if text_button(ui, "Reset", x, y) {
                action = Some(Action::ResetVideosFolder);
            }
        }
        let ffmpeg = self.ffmpeg.as_ref();
        let help = ffmpeg.map_or(
            "Needed to record. It is free from ffmpeg.org".into(),
            |path| path.to_string_lossy(),
        );
        let y = label(ui, area, 5, "ffmpeg", &help);
        let x = right - ui.width("Change…", SMALL);
        if text_button(ui, "Change…", x, y) {
            action = Some(Action::Pick(Pick::Ffmpeg));
        }
        action
    }

    fn view_folders(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let game = self.game.as_ref().map(|game| game.files.path());
        let help = game.map_or("It couldn't be found".into(), |path| path.to_string_lossy());
        let y = label(ui, area, 0, "Rhythia", &help);
        let x = area.max.x - ui.width("Change…", SMALL);
        if text_button(ui, "Change…", x, y) {
            action = Some(Action::Pick(Pick::Game));
        }

        let help = match (&self.saved.maps_folder, self.folder_maps) {
            (None, _) => "Lists maps from a folder, along with Rhythia's".to_owned(),
            (Some(folder), None) => format!("Looking in {}", folder.display()),
            (Some(folder), Some(1)) => format!("1 map in {}", folder.display()),
            (Some(folder), Some(count)) => format!("{count} maps in {}", folder.display()),
        };
        let y = label(ui, area, 1, "More maps", &help);
        let mut x = area.max.x - ui.width("Change…", SMALL);
        if self.saved.maps_folder.is_none() {
            x = area.max.x - ui.width("Choose…", SMALL);
            if text_button(ui, "Choose…", x, y) {
                action = Some(Action::Pick(Pick::MapsFolder));
            }
            return action;
        }
        if text_button(ui, "Change…", x, y) {
            action = Some(Action::Pick(Pick::MapsFolder));
        }
        x -= ui.width("Remove", SMALL) + 16.0;
        if text_button(ui, "Remove", x, y) {
            action = Some(Action::RemoveMapsFolder);
        }
        action
    }
}

fn view_audio(ui: &mut Ui, area: Rect, audio: &mut Audio) {
    let x = area.max.x - SLIDER_WIDTH - 8.0;
    let y = label(ui, area, 0, "Volume", "");
    let value = format!("{:.0}%", audio.volume * 100.0);
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, SMALL);
    if let Some(part) = slider(ui, x, y, SLIDER_WIDTH, Some(audio.volume)) {
        audio.volume = (part * 100.0).round() / 100.0;
    }

    let y = label(ui, area, 1, "Hit sounds", "Which one depends on the look");
    let value = format!("{:.0}%", audio.hit_volume * 100.0);
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, SMALL);
    if let Some(part) = slider(ui, x, y, SLIDER_WIDTH, Some(audio.hit_volume)) {
        audio.hit_volume = (part * 100.0).round() / 100.0;
    }

    let help = "Raise it if notes come too early";
    let y = label(ui, area, 2, "Offset", help);
    let value = match audio.offset_ms {
        0.0 => "0 ms".to_owned(),
        offset => format!("{offset:+.0} ms"),
    };
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, SMALL);
    let (start, end) = OFFSETS_MS.into_inner();
    let part = (audio.offset_ms - start) / (end - start);
    if let Some(part) = slider(ui, x, y, SLIDER_WIDTH, Some(part)) {
        let offset = start + part * (end - start);
        audio.offset_ms = (offset / OFFSET_STEP_MS).round() * OFFSET_STEP_MS;
    }
}

fn resolution_name([_, height]: [u32; 2]) -> String {
    match height {
        2160 => "4K".to_owned(),
        _ => format!("{height}p"),
    }
}

/// Names a row, and returns where its middle is.
fn label(ui: &mut Ui, area: Rect, row: usize, name: &str, help: &str) -> f32 {
    let y = area.min.y + TOP + (row as f32 + 0.5) * ROW_HEIGHT;
    let style = Style {
        colour: TEXT,
        ..SMALL
    };
    let name_y = if help.is_empty() { y } else { y - 8.0 };
    ui.text(name, area.min.x, name_y, Align::Left, 160.0, style);
    let style = Style::new(11.0, Weight::Regular, FAINT);
    ui.text(help, area.min.x, y + 8.0, Align::Left, 330.0, style);
    y
}
