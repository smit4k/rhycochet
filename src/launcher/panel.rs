//! The settings, which are shown on top of everything else.

use clap::ValueEnum;
use glam::Vec2;

use super::widgets::{LABEL, SMALL, SWITCH_WIDTH, VALUE, segments, slider, switch, text_button};
use super::{Action, Launcher, Pick};
use crate::settings::{
    Audio, Encoder, FPS_LIMITS, Graphics, OFFSETS_MS, Quality, RESOLUTIONS, SAMPLES, Settings,
    VIDEO_FPS, Video,
};
use crate::ui::theme::{BACKGROUND, BORDER, FAINT, HOVER, MUTED, PANEL, SEGMENT, TEXT};
use crate::ui::{Align, Rect, Style, Ui, Weight};

const SIZE: Vec2 = Vec2::new(780.0, 440.0);
const TABS_WIDTH: f32 = 160.0;
const TOP: f32 = 62.0;
const ROW_HEIGHT: f32 = 56.0;
const PADDING: f32 = 24.0;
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

impl Launcher {
    pub(super) fn view_settings(&mut self, ui: &mut Ui, window: Vec2, tab: Tab) -> Option<Action> {
        let shown = ui.ease_from(("settings", 0), 0.0, 1.0);
        ui.opacity = shown;
        let everything = Rect::new(0.0, 0.0, window.x, window.y);
        ui.fill(everything, 0.0, BACKGROUND.with_w(0.75));
        let mut corner = ((window - SIZE) / 2.0).round();
        corner.y += 10.0 * (1.0 - shown);
        let panel = Rect::new(corner.x, corner.y, SIZE.x, SIZE.y);
        ui.fill(panel, 14.0, PANEL);
        ui.outline(panel, 14.0, SEGMENT);
        let line = Rect::new(corner.x + TABS_WIDTH, corner.y + 1.0, 1.0, SIZE.y - 2.0);
        ui.fill(line, 0.0, BORDER);

        let heading = Style::new(17.0, Weight::SemiBold, TEXT);
        let left = corner.x + PADDING;
        let y = corner.y + 34.0;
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
            let top = corner.y + TOP + 4.0 + i as f32 * 38.0;
            let row = Rect::new(corner.x + 12.0, top, TABS_WIDTH - 24.0, 36.0);
            let response = ui.button(row);
            let is_lit = response.hovered || response.pressed;
            let light = ui.ease(("tab", i), f32::from(is_lit));
            let on = ui.ease(("tab on", i), f32::from(option == tab));
            ui.fill(row, 8.0, HOVER.with_w(HOVER.w * light * (1.0 - on)));
            ui.fill(row, 8.0, SEGMENT.with_w(on));
            let style = Style {
                colour: MUTED.lerp(TEXT, light.max(on)),
                ..LABEL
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
            Tab::Graphics => self.view_graphics(ui, content, &mut changed.graphics),
            Tab::Audio => view_audio(ui, content, &mut changed.audio),
            Tab::Recording => action = self.view_video(ui, content, &mut changed.video),
            Tab::Folders => action = self.view_folders(ui, content),
            Tab::Discord => {
                let name = "Rich Presence";
                let help = "Show what you're watching on your profile";
                let y = label(ui, content, 0, name, help);
                let on = &mut changed.discord;
                view_switch(ui, content, y, name, on);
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
        if settings != default
            && text_button(ui, "Use defaults", left, panel.max.y - 30.0, Align::Left)
        {
            changed = default;
        }
        if changed != settings {
            action = Some(Action::SetSettings(changed));
        }

        let close = text_button(ui, "Close", content.max.x, y, Align::Right);
        let outside = |ends: [Vec2; 2]| ends.into_iter().all(|end| !panel.contains(end));
        if close || ui.mouse.click.is_some_and(outside) {
            self.tab = None;
        }
        ui.opacity = 1.0;
        action
    }

    fn view_graphics(&mut self, ui: &mut Ui, area: Rect, graphics: &mut Graphics) {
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
        if let Some(i) = view_choices(ui, area, y, "Resolution", &names, chosen) {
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
        if let Some(i) = view_choices(ui, area, y, "FPS limit", &names, chosen) {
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
        if let Some(i) = view_choices(ui, area, y, "Anti-aliasing", &names, chosen) {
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
            view_switch(ui, area, y, name, on);
        }
    }

    fn view_video(&self, ui: &mut Ui, area: Rect, video: &mut Video) -> Option<Action> {
        let right = area.max.x;
        let y = label(ui, area, 0, "Resolution", "");
        let names = RESOLUTIONS.map(resolution_name);
        let chosen = RESOLUTIONS.iter().position(|&r| r == video.resolution);
        if let Some(i) = view_choices(ui, area, y, "Resolution", &names, chosen) {
            video.resolution = RESOLUTIONS[i];
        }
        let y = label(ui, area, 1, "Frames per second", "");
        let names = VIDEO_FPS.map(|fps| fps.to_string());
        let chosen = VIDEO_FPS.iter().position(|&fps| fps == video.fps);
        if let Some(i) = view_choices(ui, area, y, "Frames per second", &names, chosen) {
            video.fps = VIDEO_FPS[i];
        }
        let y = label(ui, area, 2, "Quality", "Higher makes larger files");
        let all = Quality::value_variants();
        let names = ["Low", "Medium", "High"].map(str::to_owned);
        let chosen = all.iter().position(|&quality| quality == video.quality);
        if let Some(i) = view_choices(ui, area, y, "Quality", &names, chosen) {
            video.quality = all[i];
        }
        let help = "CPU works everywhere. GPU leaves the CPU free";
        let y = label(ui, area, 3, "Encoder", help);
        let all = Encoder::value_variants();
        let names = ["CPU", "GPU"].map(str::to_owned);
        let chosen = all.iter().position(|&encoder| encoder == video.encoder);
        if let Some(i) = view_choices(ui, area, y, "Encoder", &names, chosen) {
            video.encoder = all[i];
        }

        let mut action = None;
        let folder = self.saved.videos_folder();
        let y = label(ui, area, 4, "Save to", &folder.to_string_lossy());
        if text_button(ui, "Change…", right, y, Align::Right) {
            action = Some(Action::Pick(Pick::VideosFolder));
        }
        if self.saved.videos_folder.is_some() {
            let x = right - ui.width("Change…", LABEL) - 20.0;
            if text_button(ui, "Reset", x, y, Align::Right) {
                action = Some(Action::ResetVideosFolder);
            }
        }
        let ffmpeg = self.ffmpeg.as_ref();
        let help = ffmpeg.map_or(
            "Needed to record. It is free from ffmpeg.org".into(),
            |path| path.to_string_lossy(),
        );
        let y = label(ui, area, 5, "ffmpeg", &help);
        if text_button(ui, "Change…", right, y, Align::Right) {
            action = Some(Action::Pick(Pick::Ffmpeg));
        }
        action
    }

    fn view_folders(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let game = self.game.as_ref().map(|game| game.files.path());
        let help = game.map_or("It couldn't be found".into(), |path| path.to_string_lossy());
        let y = label(ui, area, 0, "Rhythia", &help);
        let right = area.max.x;
        if text_button(ui, "Change…", right, y, Align::Right) {
            action = Some(Action::Pick(Pick::Game));
        }

        let help = match (&self.saved.maps_folder, self.folder_maps) {
            (None, _) => "Lists maps from a folder, along with Rhythia's".to_owned(),
            (Some(folder), None) => format!("Looking in {}", folder.display()),
            (Some(folder), Some(1)) => format!("1 map in {}", folder.display()),
            (Some(folder), Some(count)) => format!("{count} maps in {}", folder.display()),
        };
        let y = label(ui, area, 1, "More maps", &help);
        if self.saved.maps_folder.is_none() {
            if text_button(ui, "Choose…", right, y, Align::Right) {
                action = Some(Action::Pick(Pick::MapsFolder));
            }
            return action;
        }
        if text_button(ui, "Change…", right, y, Align::Right) {
            action = Some(Action::Pick(Pick::MapsFolder));
        }
        let x = right - ui.width("Change…", LABEL) - 20.0;
        if text_button(ui, "Remove", x, y, Align::Right) {
            action = Some(Action::RemoveMapsFolder);
        }
        action
    }
}

/// Adds a switch to the row whose middle is at `y`.
fn view_switch(ui: &mut Ui, area: Rect, y: f32, name: &'static str, on: &mut bool) {
    let whole = Rect::new(area.min.x, y - 25.0, area.size().x, 50.0);
    if ui.button(whole).clicked {
        *on = !*on;
    }
    switch(ui, name, area.max.x - SWITCH_WIDTH, y, *on);
}

/// Adds a few choices to the end of the row whose middle is at `y`.
fn view_choices(
    ui: &mut Ui,
    area: Rect,
    y: f32,
    name: &'static str,
    names: &[String],
    chosen: Option<usize>,
) -> Option<usize> {
    let widths = names.iter().map(|name| ui.width(name, LABEL));
    let widest = widths.fold(0.0, f32::max);
    let width = (widest + 26.0) * names.len() as f32 + 6.0;
    let place = Rect::new(area.max.x - width, y - 17.0, width, 34.0);
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    segments(ui, name, place, &names, chosen)
}

fn view_audio(ui: &mut Ui, area: Rect, audio: &mut Audio) {
    let x = area.max.x - SLIDER_WIDTH - 8.0;
    let y = label(ui, area, 0, "Volume", "");
    let value = format!("{:.0}%", audio.volume * 100.0);
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, LABEL);
    if let Some(part) = slider(ui, "Volume", x, y, SLIDER_WIDTH, Some(audio.volume)) {
        audio.volume = (part * 100.0).round() / 100.0;
    }

    let y = label(ui, area, 1, "Hit sounds", "Which one depends on the look");
    let value = format!("{:.0}%", audio.hit_volume * 100.0);
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, LABEL);
    if let Some(part) = slider(ui, "Hit sounds", x, y, SLIDER_WIDTH, Some(audio.hit_volume)) {
        audio.hit_volume = (part * 100.0).round() / 100.0;
    }

    let help = "Raise it if notes come too early";
    let y = label(ui, area, 2, "Offset", help);
    let value = match audio.offset_ms {
        0.0 => "0 ms".to_owned(),
        offset => format!("{offset:+.0} ms"),
    };
    ui.text(&value, x - 18.0, y, Align::Right, 60.0, LABEL);
    let (start, end) = OFFSETS_MS.into_inner();
    let part = (audio.offset_ms - start) / (end - start);
    if let Some(part) = slider(ui, "Offset", x, y, SLIDER_WIDTH, Some(part)) {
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
    let name_y = if help.is_empty() { y } else { y - 9.0 };
    ui.text(name, area.min.x, name_y, Align::Left, 200.0, VALUE);
    let style = Style {
        colour: FAINT,
        ..SMALL
    };
    ui.text(help, area.min.x, y + 10.0, Align::Left, 380.0, style);
    y
}
