//! The settings, which are shown instead of everything else.

use clap::ValueEnum;
use glam::Vec2;

use super::view::{MARGIN, SEARCH_HEIGHT};
use super::widgets::{
    LABEL, SMALL, Scroll, big_button, checkbox, choices, row as lit_row, slider, text_button,
};
use super::{Action, Launcher, Pick};
use crate::settings::{
    Audio, Encoder, FPS_LIMITS, Graphics, OFFSETS_MS, Quality, RESOLUTIONS, SAMPLES, Settings,
    VIDEO_FPS, Video,
};
use crate::ui::theme::{BORDER, MUTED, PANEL, TEXT};
use crate::ui::{Align, Rect, Style, Ui};

const TABS_WIDTH: f32 = 200.0;
const TAB_HEIGHT: f32 = 40.0;
/// Between the settings and the sides of the page.
const PADDING: f32 = 48.0;
const MOST_WIDTH: f32 = 820.0;
const HEADING_HEIGHT: f32 = 77.0;
const ROW_HEIGHT: f32 = 69.0;
const SLIDER_WIDTH: f32 = 220.0;
const BOX_SIZE: f32 = 20.0;
/// Every value of the offset is a multiple of this.
const OFFSET_STEP_MS: f32 = 5.0;

const NAME: Style = Style::new(16.0, TEXT);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Graphics,
    Audio,
    Recording,
    Folders,
    Discord,
}

impl Tab {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Graphics, "Graphics"),
        (Self::Audio, "Audio"),
        (Self::Recording, "Recording"),
        (Self::Folders, "Folders"),
        (Self::Discord, "Discord"),
    ];
}

impl Launcher {
    pub(super) fn view_settings(&mut self, ui: &mut Ui, window: Vec2, tab: Tab) -> Option<Action> {
        ui.fill(Rect::new(0.0, 0.0, TABS_WIDTH, window.y), 0.0, PANEL);
        let line = Rect::new(TABS_WIDTH - 1.0, 0.0, 1.0, window.y);
        ui.fill(line, 0.0, BORDER);
        let y = SEARCH_HEIGHT / 2.0;
        if text_button(ui, "Back to maps", MARGIN, y, Align::Left) {
            self.tab = None;
        }
        let line = Rect::new(0.0, SEARCH_HEIGHT - 1.0, TABS_WIDTH, 1.0);
        ui.fill(line, 0.0, BORDER);
        let mut title = "";
        for (i, (option, name)) in Tab::ALL.into_iter().enumerate() {
            let is_open = option == tab;
            if is_open {
                title = name;
            }
            let top = SEARCH_HEIGHT + 6.0 + i as f32 * TAB_HEIGHT;
            let row = Rect::new(0.0, top, TABS_WIDTH - 1.0, TAB_HEIGHT);
            let response = ui.button(row);
            let light = lit_row(ui, ("tab", i), row, is_open, response);
            let light = if is_open { 1.0 } else { light };
            let style = Style {
                colour: MUTED.lerp(TEXT, light),
                ..LABEL
            };
            let (y, width) = (row.centre().y, TABS_WIDTH - 2.0 * MARGIN);
            ui.text(name, MARGIN, y, Align::Left, width, style);
            if response.clicked {
                self.tab = Some(option);
                self.settings_scroll = Scroll::new("settings");
            }
        }

        let left = TABS_WIDTH + PADDING;
        let width = (window.x - left - PADDING).min(MOST_WIDTH);
        let y = HEADING_HEIGHT / 2.0 + 7.0;
        let heading = Style::new(28.0, TEXT);
        ui.text(title, left, y, Align::Left, width, heading);
        ui.fill(
            Rect::new(left, HEADING_HEIGHT - 1.0, width, 1.0),
            0.0,
            BORDER,
        );

        // Only the settings themselves can be scrolled.
        let area = Rect::new(
            TABS_WIDTH,
            HEADING_HEIGHT,
            window.x - TABS_WIDTH,
            window.y - HEADING_HEIGHT,
        );
        ui.clip = area;
        let scroll = self.settings_scroll.position;
        let rows = &mut Rows {
            left,
            top: HEADING_HEIGHT - scroll,
            width,
        };
        let settings = self.saved.settings;
        let mut changed = settings;
        let mut action = None;
        match tab {
            Tab::Graphics => self.view_graphics(ui, rows, &mut changed.graphics),
            Tab::Audio => view_audio(ui, rows, &mut changed.audio),
            Tab::Recording => action = self.view_video(ui, rows, &mut changed.video),
            Tab::Folders => action = self.view_folders(ui, rows),
            Tab::Discord => {
                let help = "Show what you're watching on your profile";
                view_switch(ui, rows, "Rich Presence", help, &mut changed.discord);
            }
        }
        let content_height = rows.top + scroll - HEADING_HEIGHT;
        self.settings_scroll.update(ui, area, content_height);
        ui.clip = Rect::EVERYWHERE;

        // Only what is on this page goes back to its default.
        let mut default = settings;
        match tab {
            Tab::Graphics => default.graphics = Settings::default().graphics,
            Tab::Audio => default.audio = Settings::default().audio,
            Tab::Recording => default.video = Settings::default().video,
            Tab::Folders => {}
            Tab::Discord => default.discord = Settings::default().discord,
        }
        if settings != default && text_button(ui, "Use defaults", left + width, y, Align::Right) {
            changed = default;
        }
        if changed != settings {
            action = Some(Action::SetSettings(changed));
        }
        action
    }

    fn view_graphics(&self, ui: &mut Ui, rows: &mut Rows, graphics: &mut Graphics) {
        let mut names = vec!["Window".to_owned()];
        names.extend(RESOLUTIONS.map(resolution_name));
        let chosen = match graphics.resolution {
            None => Some(0),
            chosen => {
                let mut all = RESOLUTIONS.iter();
                all.position(|&size| Some(size) == chosen).map(|i| i + 1)
            }
        };
        let help = "Scaled to fit the window";
        if let Some(i) = view_choices(ui, rows, "Resolution", help, &names, chosen) {
            graphics.resolution = i.checked_sub(1).map(|i| RESOLUTIONS[i]);
        }

        let mut names = vec!["None".to_owned()];
        names.extend(FPS_LIMITS.map(|limit| limit.to_string()));
        let chosen = match graphics.fps_limit {
            None => Some(0),
            Some(limit) => {
                let mut all = FPS_LIMITS.iter();
                all.position(|&other| other == limit).map(|i| i + 1)
            }
        };
        let help = "Only while playing";
        if let Some(i) = view_choices(ui, rows, "FPS limit", help, &names, chosen) {
            graphics.fps_limit = i.checked_sub(1).map(|i| FPS_LIMITS[i]);
        }

        let usable = |samples: &u32| self.sample_counts.contains(samples);
        let usable: Vec<_> = SAMPLES.into_iter().filter(usable).collect();
        let names = usable.iter().map(|samples| match samples {
            1 => "Off".to_owned(),
            _ => format!("{samples}×"),
        });
        let names: Vec<_> = names.collect();
        let mut all = usable.iter();
        let chosen = all.rposition(|&samples| samples <= graphics.samples);
        let help = "Smooths edges (MSAA)";
        if let Some(i) = view_choices(ui, rows, "Anti-aliasing", help, &names, chosen) {
            graphics.samples = usable[i];
        }

        let help = "Fill the screen while playing. F11 also works";
        view_switch(ui, rows, "Fullscreen", help, &mut graphics.fullscreen);
        let help = "Match the screen's refresh rate, so there is no tearing";
        view_switch(ui, rows, "Vertical sync", help, &mut graphics.vsync);
        let help = "Also shows how long each frame takes to prepare";
        view_switch(ui, rows, "Show FPS", help, &mut graphics.show_fps);
    }

    fn view_video(&self, ui: &mut Ui, rows: &mut Rows, video: &mut Video) -> Option<Action> {
        let names = RESOLUTIONS.map(resolution_name);
        let chosen = RESOLUTIONS.iter().position(|&r| r == video.resolution);
        if let Some(i) = view_choices(ui, rows, "Resolution", "", &names, chosen) {
            video.resolution = RESOLUTIONS[i];
        }
        let names = VIDEO_FPS.map(|fps| fps.to_string());
        let chosen = VIDEO_FPS.iter().position(|&fps| fps == video.fps);
        if let Some(i) = view_choices(ui, rows, "Frames per second", "", &names, chosen) {
            video.fps = VIDEO_FPS[i];
        }
        let all = Quality::value_variants();
        let names = ["Low", "Medium", "High"].map(str::to_owned);
        let chosen = all.iter().position(|&quality| quality == video.quality);
        let help = "Higher makes larger files";
        if let Some(i) = view_choices(ui, rows, "Quality", help, &names, chosen) {
            video.quality = all[i];
        }
        let all = Encoder::value_variants();
        let names = ["CPU", "GPU"].map(str::to_owned);
        let chosen = all.iter().position(|&encoder| encoder == video.encoder);
        let help = "CPU works everywhere. GPU leaves the CPU free";
        if let Some(i) = view_choices(ui, rows, "Encoder", help, &names, chosen) {
            video.encoder = all[i];
        }

        let folder = self.saved.videos_folder();
        let reset = self.saved.videos_folder.as_ref();
        let reset = reset.map(|_| ("Reset", Action::ResetVideosFolder));
        let change = ("Change…", Action::Pick(Pick::VideosFolder));
        let action = view_path(
            ui,
            rows,
            "Save to",
            &folder.to_string_lossy(),
            change,
            reset,
        );

        let ffmpeg = self.ffmpeg.as_ref();
        let help = ffmpeg.map_or(
            "Needed to record. It is free from ffmpeg.org".into(),
            |path| path.to_string_lossy(),
        );
        let change = ("Change…", Action::Pick(Pick::Ffmpeg));
        view_path(ui, rows, "ffmpeg", &help, change, None).or(action)
    }

    fn view_folders(&self, ui: &mut Ui, rows: &mut Rows) -> Option<Action> {
        let game = self.game.as_ref().map(|game| game.files.path());
        let help = game.map_or("It couldn't be found".into(), |path| path.to_string_lossy());
        let change = ("Change…", Action::Pick(Pick::Game));
        let action = view_path(ui, rows, "Rhythia", &help, change, None);

        let help = match (&self.saved.maps_folder, self.folder_maps) {
            (None, _) => "Lists maps from a folder, along with Rhythia's".to_owned(),
            (Some(folder), None) => format!("Looking in {}", folder.display()),
            (Some(folder), Some(1)) => format!("1 map in {}", folder.display()),
            (Some(folder), Some(count)) => format!("{count} maps in {}", folder.display()),
        };
        let has_folder = self.saved.maps_folder.is_some();
        let name = if has_folder { "Change…" } else { "Choose…" };
        let change = (name, Action::Pick(Pick::MapsFolder));
        let remove = has_folder.then_some(("Remove", Action::RemoveMapsFolder));
        view_path(ui, rows, "More maps", &help, change, remove).or(action)
    }
}

/// Where the next setting goes, below those before it.
struct Rows {
    left: f32,
    top: f32,
    width: f32,
}

impl Rows {
    fn take(&mut self, ui: &mut Ui) -> Rect {
        let row = Rect::new(self.left, self.top, self.width, ROW_HEIGHT - 1.0);
        self.top += ROW_HEIGHT;
        ui.fill(
            Rect::new(row.min.x, row.max.y, self.width, 1.0),
            0.0,
            BORDER,
        );
        row
    }
}

/// Names a row. There is something else in it from `right`.
fn label(ui: &mut Ui, row: Rect, right: f32, name: &str, help: &str) {
    let (x, y) = (row.min.x, row.centre().y);
    let width = right - MARGIN - x;
    let name_y = if help.is_empty() { y } else { y - 10.0 };
    ui.text(name, x, name_y, Align::Left, width, NAME);
    let style = Style {
        size: LABEL.size,
        ..SMALL
    };
    ui.text(help, x, y + 11.0, Align::Left, width, style);
}

/// Something that can be on or off.
fn view_switch(ui: &mut Ui, rows: &mut Rows, name: &'static str, help: &str, on: &mut bool) {
    let row = rows.take(ui);
    let response = ui.button(row);
    let is_lit = response.hovered || response.pressed;
    let light = ui.ease((name, 0), f32::from(is_lit));
    let mut place = row;
    place.min.x = row.max.x - BOX_SIZE;
    checkbox(ui, place, BOX_SIZE, on.then_some(TEXT), light);
    label(ui, row, place.min.x, name, help);
    if response.clicked {
        *on = !*on;
    }
}

/// A few choices next to each other. Returns one that is clicked.
fn view_choices(
    ui: &mut Ui,
    rows: &mut Rows,
    name: &'static str,
    help: &str,
    names: &[String],
    chosen: Option<usize>,
) -> Option<usize> {
    let row = rows.take(ui);
    let widths = names.iter().map(|name| ui.width(name, LABEL) + 28.0);
    let widths: Vec<_> = widths.collect();
    let left = row.max.x - widths.iter().sum::<f32>();
    label(ui, row, left, name, help);
    let mut x = left;
    let places = widths.into_iter().map(|width| {
        let place = Rect::new(x, row.centre().y - 18.0, width, 36.0);
        x += width;
        place
    });
    let all = places.zip(names.iter().map(String::as_str));
    choices(ui, name, all, chosen)
}

/// Something with a button to change where it is, and maybe one to forget that.
fn view_path(
    ui: &mut Ui,
    rows: &mut Rows,
    name: &str,
    help: &str,
    (change, does): (&'static str, Action),
    forget: Option<(&'static str, Action)>,
) -> Option<Action> {
    let row = rows.take(ui);
    let mut action = None;
    let width = ui.width(change, LABEL) + 32.0;
    let place = Rect::new(row.max.x - width, row.centre().y - 18.0, width, 36.0);
    if big_button(ui, place, change, false, true) {
        action = Some(does);
    }
    let mut left = place.min.x;
    if let Some((forget, does)) = forget {
        let x = left - MARGIN;
        if text_button(ui, forget, x, row.centre().y, Align::Right) {
            action = Some(does);
        }
        left = x - ui.width(forget, LABEL);
    }
    label(ui, row, left, name, help);
    action
}

/// Shows `value` next to a slider that is `part` of the way along. Returns how
/// far along it is being dragged to, if it is.
fn view_slider(
    ui: &mut Ui,
    rows: &mut Rows,
    name: &'static str,
    help: &str,
    value: &str,
    part: f32,
) -> Option<f32> {
    let row = rows.take(ui);
    let y = row.centre().y;
    let x = row.max.x - SLIDER_WIDTH - 70.0;
    label(ui, row, x, name, help);
    let style = Style {
        colour: TEXT,
        ..LABEL
    };
    ui.text(value, row.max.x, y, Align::Right, 64.0, style);
    slider(ui, name, x, y, SLIDER_WIDTH, Some(part))
}

fn view_audio(ui: &mut Ui, rows: &mut Rows, audio: &mut Audio) {
    let percent = |part: f32| format!("{:.0}%", part * 100.0);
    let value = percent(audio.volume);
    if let Some(part) = view_slider(ui, rows, "Volume", "", &value, audio.volume) {
        audio.volume = (part * 100.0).round() / 100.0;
    }
    let (help, value) = ("Which one depends on the look", percent(audio.hit_volume));
    if let Some(part) = view_slider(ui, rows, "Hit sounds", help, &value, audio.hit_volume) {
        audio.hit_volume = (part * 100.0).round() / 100.0;
    }

    let value = match audio.offset_ms {
        0.0 => "0 ms".to_owned(),
        offset => format!("{offset:+.0} ms"),
    };
    let (start, end) = OFFSETS_MS.into_inner();
    let part = (audio.offset_ms - start) / (end - start);
    let help = "Raise it if notes come too early";
    if let Some(part) = view_slider(ui, rows, "Offset", help, &value, part) {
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
