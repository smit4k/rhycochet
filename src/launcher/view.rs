//! What the launcher looks like.

use std::time::Instant;

use clap::ValueEnum;
use glam::{Vec2, Vec4};

use super::panel::{Switches, Tab};
use super::saved::{LENGTHS, SIZES, Saved};
use super::widgets::{SMALL, SWITCH_WIDTH, slider, switch, text_button, value_at};
use super::{Action, Launcher, Look, Menu, Mode, Pick};
use crate::dance::{self, Cursor, Options};
use crate::library::Entry;
use crate::settings::name;
use crate::ui::theme::{
    self, BACKGROUND, BORDER, FAINT, HOVER, MUTED, PANEL, RED, SEGMENT, TEXT, TRACK,
};
use crate::ui::{Align, Mouse, Rect, Response, Style, Ui, Weight};

const SIDEBAR_WIDTH: f32 = 300.0;
const SIDEBAR_TOP: f32 = 100.0;
const SIDEBAR_BOTTOM: f32 = 44.0;
const HEADER_HEIGHT: f32 = 60.0;
const CONTROLS_HEIGHT: f32 = 104.0;
/// How far each row of controls is from the top of them all.
const CONTROL_ROWS: [f32; 2] = [32.0, 74.0];
const MENU_WIDTH: f32 = 300.0;
/// How tall the panel for a recording is.
const RECORDING_HEIGHT: f32 = 44.0;
const MENU_ROW_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 48.0;
const ROW_SPACING: f32 = 4.0;
const PADDING: f32 = 16.0;
const SLIDER_WIDTH: f32 = 64.0;

const BODY: Style = Style::new(13.0, Weight::Medium, TEXT);

/// Values that move smoothly to where they should be.
pub struct Animation {
    last_frame: Instant,
    /// How far down the list is, and where it is going.
    scroll: f32,
    scroll_target: f32,
    /// Whether the list should move to show the selected map.
    pub show_selected: bool,
    /// The left and right of the light behind the chosen look.
    look: Option<[f32; 2]>,
    hud: f32,
    pub(super) switches: Switches,
}

impl Animation {
    pub fn new(saved: &Saved) -> Self {
        Self {
            last_frame: Instant::now(),
            scroll: 0.0,
            scroll_target: 0.0,
            show_selected: false,
            look: None,
            hud: f32::from(saved.show_hud),
            switches: Switches::new(&saved.settings.graphics),
        }
    }

    /// Leaves out the time since the last frame.
    pub fn skip(&mut self) {
        self.last_frame = Instant::now();
    }
}

/// Moves most of the way there in 50 ms.
pub(super) fn approach(value: &mut f32, target: f32, seconds: f32) {
    *value += (target - *value) * (1.0 - (-seconds / 0.05).exp());
    if (*value - target).abs() < 0.01 {
        *value = target;
    }
}

impl Launcher {
    /// Lays out a frame. Returns what was clicked, and the size in pixels of
    /// the preview.
    pub(super) fn view(&mut self, ui: &mut Ui, size: Vec2) -> (Option<Action>, [u32; 2]) {
        let seconds = self.animation.last_frame.elapsed().as_secs_f32();
        self.animation.last_frame = Instant::now();

        let left = SIDEBAR_WIDTH;
        let width = size.x - left;
        let preview_height = size.y - HEADER_HEIGHT - CONTROLS_HEIGHT;
        let preview = Rect::new(left, HEADER_HEIGHT, width, preview_height);
        let pixels = ui.picture(preview);

        // Nothing else can be used while a menu or the settings are open.
        let mouse = ui.mouse;
        let (menu, tab) = (self.menu, self.tab);
        if menu.is_some() || tab.is_some() {
            ui.mouse = Mouse::default();
        }
        let mut action = self.view_maps(ui, size.y, seconds);
        ui.fill(Rect::new(left, 0.0, 1.0, size.y), 0.0, BORDER);
        let header = Rect::new(left + 1.0, 0.0, width - 1.0, HEADER_HEIGHT);
        self.view_header(ui, header);
        action = self.view_messages(ui, preview).or(action);
        let controls = Rect::new(left + 1.0, preview.max.y, width - 1.0, CONTROLS_HEIGHT);
        action = self.view_dance(ui, controls).or(action);
        action = self.view_controls(ui, controls, seconds).or(action);
        ui.mouse = mouse;
        if let Some((menu, corner)) = menu {
            action = self.view_menu(ui, menu, corner).or(action);
        }
        if let Some(tab) = tab {
            action = self.view_settings(ui, size, tab, seconds).or(action);
        }

        if self.dragging_file {
            let window = Rect::new(0.0, 0.0, size.x, size.y);
            ui.fill(window, 0.0, BACKGROUND.with_w(0.85));
            ui.outline(window.shrink(12.0), 8.0, MUTED);
            let style = Style::new(15.0, Weight::SemiBold, TEXT);
            let text = "Drop a map or Rhythia settings";
            ui.text(
                text,
                size.x / 2.0,
                size.y / 2.0,
                Align::Centre,
                size.x,
                style,
            );
        }
        (action, pixels)
    }

    fn view_maps(&mut self, ui: &mut Ui, height: f32, seconds: f32) -> Option<Action> {
        let mut action = None;
        ui.fill(Rect::new(0.0, 0.0, SIDEBAR_WIDTH, height), 0.0, PANEL);

        let list_height = height - SIDEBAR_TOP - SIDEBAR_BOTTOM;
        let list = Rect::new(0.0, SIDEBAR_TOP, SIDEBAR_WIDTH, list_height);
        let found = &self.found;
        let selected = self.selected.as_ref().map(|selected| &selected.entry.path);
        let step = ROW_HEIGHT + ROW_SPACING;

        let animation = &mut self.animation;
        if ui.mouse.position.is_some_and(|mouse| list.contains(mouse)) {
            animation.scroll_target += ui.mouse.scroll;
        }
        if std::mem::take(&mut animation.show_selected)
            && let Some(i) = found.iter().position(|entry| Some(&entry.path) == selected)
        {
            let top = i as f32 * step;
            let lowest = top + ROW_HEIGHT - list_height;
            animation.scroll_target = animation.scroll_target.clamp(lowest.min(top), top);
        }
        let content_height = found.len() as f32 * step - ROW_SPACING;
        let furthest = (content_height - list_height).max(0.0);
        animation.scroll_target = animation.scroll_target.clamp(0.0, furthest);
        approach(&mut animation.scroll, animation.scroll_target, seconds);
        let scroll = animation.scroll.clamp(0.0, furthest);

        let first = (scroll / step) as usize;
        let count = (list_height / step) as usize + 2;
        for (i, entry) in found.iter().enumerate().skip(first).take(count) {
            let top = SIDEBAR_TOP + i as f32 * step - scroll;
            let row = Rect::new(8.0, top, SIDEBAR_WIDTH - 16.0, ROW_HEIGHT);
            let response = ui.button(row, list);
            let selected = Some(&entry.path) == selected;
            if response.clicked && !selected {
                action = Some(Action::Select(entry.path.clone()));
            }
            view_row(ui, entry, row, selected, response);
        }
        if found.is_empty() {
            let text = if self.query.is_empty() {
                "No maps yet"
            } else {
                "No maps found"
            };
            let x = SIDEBAR_WIDTH / 2.0;
            ui.text(text, x, SIDEBAR_TOP + 32.0, Align::Centre, 260.0, SMALL);
        }
        if furthest > 0.0 {
            let length = (list_height * list_height / content_height).max(24.0);
            let top = SIDEBAR_TOP + (list_height - length) * scroll / furthest;
            let bar = Rect::new(SIDEBAR_WIDTH - 5.0, top, 3.0, length);
            ui.fill(bar, 1.5, SEGMENT);
        }

        // These cover the rows that are partly outside the list.
        ui.fill(Rect::new(0.0, 0.0, SIDEBAR_WIDTH, SIDEBAR_TOP), 0.0, PANEL);
        let title = Style::new(17.0, Weight::SemiBold, TEXT);
        ui.text("rhycochet", PADDING, 28.0, Align::Left, 200.0, title);
        self.view_search(ui, Rect::new(8.0, 56.0, SIDEBAR_WIDTH - 16.0, 32.0));

        let top = height - SIDEBAR_BOTTOM;
        ui.fill(
            Rect::new(0.0, top, SIDEBAR_WIDTH, SIDEBAR_BOTTOM),
            0.0,
            PANEL,
        );
        ui.fill(Rect::new(0.0, top, SIDEBAR_WIDTH, 1.0), 0.0, BORDER);
        let middle = top + SIDEBAR_BOTTOM / 2.0;
        if text_button(ui, "Open a map file", PADDING, middle) {
            action = Some(Action::Pick(Pick::Map));
        }
        let x = SIDEBAR_WIDTH - PADDING - ui.width("Settings", SMALL);
        if text_button(ui, "Settings", x, middle) {
            self.tab = Some(Tab::Graphics);
        }
        action
    }

    /// Typing always goes here, so it doesn't have to be clicked first.
    fn view_search(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, 6.0, TRACK);
        ui.outline(area, 6.0, BORDER);
        let (x, y) = (area.min.x + 10.0, area.centre().y);
        let width = area.size().x - 20.0;
        if self.query.is_empty() {
            let text = match self.entries().count() {
                1 => "Type to search 1 map".to_owned(),
                count => format!("Type to search {count} maps"),
            };
            let style = Style::new(12.0, Weight::Regular, FAINT);
            ui.text(&text, x, y, Align::Left, width, style);
        } else {
            let style = Style::new(12.0, Weight::Regular, TEXT);
            ui.text(&self.query, x, y, Align::Left, width, style);
            let end = x + ui.width(&self.query, style).min(width) + 1.0;
            ui.fill(Rect::new(end, y - 7.0, 1.0, 14.0), 0.0, TEXT);
        }
    }

    fn view_header(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, 0.0, BACKGROUND);
        let bottom = area.max.y - 1.0;
        ui.fill(
            Rect::new(area.min.x, bottom, area.size().x, 1.0),
            0.0,
            BORDER,
        );
        let Some(selected) = &self.selected else {
            return;
        };
        let entry = &selected.entry;
        let x = area.min.x + PADDING;
        let width = area.size().x - 2.0 * PADDING;
        let title = Style::new(15.0, Weight::SemiBold, TEXT);
        ui.text(&entry.title, x, 22.0, Align::Left, width, title);
        let mut x = x;
        let end = x + width;
        let mut detail = |text: &str, colour: Vec4| {
            let style = Style { colour, ..SMALL };
            ui.text(text, x, 41.0, Align::Left, (end - x).max(0.0), style);
            x += ui.width(text, style) + 10.0;
        };
        if !entry.mappers.is_empty() {
            detail(&format!("Mapped by {}", entry.mappers), MUTED);
        }
        detail(&entry.difficulty_name, bright_difficulty(entry.difficulty));
        let mut details = Vec::new();
        details.extend(entry.star_rating.map(|stars| format!("{stars:.2} ★")));
        details.push(format_length(entry.length_ms));
        details.push(format!("{} notes", selected.map.notes.len()));
        for text in details {
            detail(&text, MUTED);
        }
    }

    /// Anything that has to be said is on top of the preview.
    fn view_messages(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let centre = area.centre();
        let width = area.size().x - 4.0 * PADDING;
        let missing = if self.game.is_none() {
            Some((
                "Rhythia is needed for its look",
                "Find rhythia.exe",
                Pick::Game,
            ))
        } else if self.selected.is_none() {
            Some(("Drop a map here", "Open a map file", Pick::Map))
        } else {
            None
        };
        if let Some((text, button, pick)) = missing {
            let style = Style::new(15.0, Weight::SemiBold, TEXT);
            ui.text(text, centre.x, centre.y - 14.0, Align::Centre, width, style);
            let x = centre.x - ui.width(button, SMALL) / 2.0;
            if text_button(ui, button, x, centre.y + 14.0) {
                action = Some(Action::Pick(pick));
            }
        }

        let recording = self.view_recording(ui, area);
        action = recording.or(action);
        let busy = self.recording.is_some() || self.recorded.is_some();
        let bottom = area.max.y
            - if busy {
                RECORDING_HEIGHT + PADDING
            } else {
                0.0
            };

        let note = match (&self.error, &self.game) {
            (Some(error), _) => Some((error.clone(), RED)),
            (None, _) if self.needs_ffmpeg => {
                let text = "Recording needs ffmpeg, which is free from ffmpeg.org";
                Some((text.to_owned(), TEXT))
            }
            (None, Some(game))
                if self.saved.look != Look::Stock && !game.profile.unsupported.is_empty() =>
            {
                let settings = game.profile.unsupported.join(", ");
                Some((format!("Not drawn like the game yet: {settings}"), MUTED))
            }
            _ => None,
        };
        if let Some((text, colour)) = note {
            let style = Style::new(11.0, Weight::Regular, colour);
            let max_width = area.size().x - 2.0 * PADDING - 16.0;
            let width = ui.width(&text, style).min(max_width) + 16.0;
            let left = area.min.x + PADDING;
            let mut back = Rect::new(left, bottom - 36.0, width, 24.0);
            let y = back.centre().y;
            let button = "Find ffmpeg.exe";
            let offers_ffmpeg = self.needs_ffmpeg && self.error.is_none();
            if offers_ffmpeg {
                back.max.x += ui.width(button, SMALL) + 16.0;
            }
            ui.fill(back, 6.0, PANEL.with_w(0.85));
            ui.text(&text, left + 8.0, y, Align::Left, max_width, style);
            if offers_ffmpeg && text_button(ui, button, left + width + 8.0, y) {
                action = Some(Action::Pick(Pick::Ffmpeg));
            }
        }
        action
    }

    /// How the video being recorded is going, or that it is done.
    fn view_recording(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let (text, detail, part, buttons) = match (&self.recording, &self.recorded) {
            (Some(job), _) if job.is_cancelled() => {
                ("Cancelling…".to_owned(), String::new(), None, vec![])
            }
            (Some(job), _) => {
                let mut detail = format!("{:.0}%", job.part() * 100.0);
                if let Some(left) = job.time_left() {
                    let left = format_length(left.as_millis() as u32);
                    detail = format!("{left} left   {detail}");
                }
                (
                    format!("Recording {}", job.title),
                    detail,
                    Some(job.part()),
                    vec![("Cancel", Action::CancelRecording)],
                )
            }
            (None, Some(path)) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                (
                    format!("Saved {name}"),
                    String::new(),
                    None,
                    vec![
                        ("Close", Action::DismissRecorded),
                        ("Show in folder", Action::ShowRecorded),
                    ],
                )
            }
            (None, None) => return None,
        };
        let back = Rect {
            min: Vec2::new(area.min.x + PADDING, area.max.y - 12.0 - RECORDING_HEIGHT),
            max: Vec2::new(area.max.x - PADDING, area.max.y - 12.0),
        };
        ui.fill(back, 8.0, PANEL.with_w(0.92));
        ui.outline(back, 8.0, SEGMENT);
        let y = back.centre().y - if part.is_some() { 4.0 } else { 0.0 };
        let mut action = None;
        let mut right = back.max.x - 16.0;
        for (name, does) in buttons {
            let x = right - ui.width(name, SMALL);
            if text_button(ui, name, x, y) {
                action = Some(does);
            }
            right = x - 20.0;
        }
        ui.text(&detail, right, y, Align::Right, 160.0, SMALL);
        right -= ui.width(&detail, SMALL) + 16.0;
        let left = back.min.x + 14.0;
        ui.text(&text, left, y, Align::Left, right - left, BODY);
        if let Some(part) = part {
            let width = back.size().x - 28.0;
            let track = Rect::new(left, back.max.y - 11.0, width, 3.0);
            ui.fill(track, 1.5, SEGMENT);
            let filled = Rect::new(left, track.min.y, width * part, 3.0);
            ui.fill(filled, 1.5, TEXT);
        }
        action
    }

    /// The first row of controls, for how the cursor moves and looks.
    fn view_dance(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        ui.fill(area, 0.0, BACKGROUND);
        let line = Rect::new(area.min.x, area.min.y, area.size().x, 1.0);
        ui.fill(line, 0.0, BORDER);

        let mut action = None;
        let options = self.saved.dance;
        let y = area.min.y + CONTROL_ROWS[0];
        let mut x = area.min.x + PADDING;
        for (menu, label, chosen, all) in [
            (
                Menu::Style,
                "Dance",
                title(options.style),
                titles::<dance::Style>(),
            ),
            (
                Menu::Cursor,
                "Cursor",
                title(options.cursor),
                titles::<Cursor>(),
            ),
        ] {
            // It stays the same size whatever is chosen.
            let widths = all.iter().map(|name| ui.width(name, SMALL));
            let value_width = widths.fold(0.0, f32::max);
            let label_width = ui.width(label, SMALL);
            let width = label_width + value_width + 44.0;
            let button = Rect::new(x, y - 16.0, width, 32.0);
            let response = ui.button(button, button);
            let open = self.menu.is_some_and(|(open, _)| open == menu);
            let bright = open || response.hovered || response.pressed;
            ui.fill(button, 8.0, TRACK);
            ui.outline(button, 8.0, if bright { SEGMENT } else { BORDER });
            ui.text(label, x + 10.0, y, Align::Left, label_width + 1.0, SMALL);
            let style = Style {
                colour: TEXT,
                ..SMALL
            };
            let left = x + label_width + 18.0;
            ui.text(&chosen, left, y, Align::Left, value_width + 1.0, style);
            let colour = if bright { TEXT } else { FAINT };
            let style = Style::new(7.0, Weight::Regular, colour);
            ui.text("▼", button.max.x - 10.0, y, Align::Right, 12.0, style);
            if response.clicked {
                self.menu = Some((menu, Vec2::new(x, y - 20.0)));
            }
            x = button.max.x + 8.0;
        }

        x += 8.0;
        let default = Options::default();
        // The game's own settings decide these for its cursor.
        let enabled = options.cursor != Cursor::Rhythia;
        for (label, value, default, range) in [
            ("Size", options.size, default.size, SIZES),
            ("Trail", options.length, default.length, LENGTHS),
        ] {
            let label_width = ui.width(label, SMALL);
            let colour = if enabled { MUTED } else { SEGMENT };
            let style = Style { colour, ..SMALL };
            ui.text(label, x, y, Align::Left, label_width + 1.0, style);
            let left = x + label_width + 10.0;
            let part = (value - range.start) / (range.end - range.start);
            if let Some(part) = slider(ui, left, y, SLIDER_WIDTH, enabled.then_some(part)) {
                let value = value_at(part, range, default);
                action = Some(Action::SetDance(match label {
                    "Size" => Options {
                        size: value,
                        ..options
                    },
                    _ => Options {
                        length: value,
                        ..options
                    },
                }));
            }
            x = left + SLIDER_WIDTH + 18.0;
        }
        action
    }

    /// Goes up from `corner`, which is its bottom left.
    fn view_menu(&mut self, ui: &mut Ui, menu: Menu, corner: Vec2) -> Option<Action> {
        let options = self.saved.dance;
        let choices = match menu {
            Menu::Style => choices(options.style, |style| {
                Action::SetDance(Options { style, ..options })
            }),
            Menu::Cursor => choices(options.cursor, |cursor| {
                Action::SetDance(Options { cursor, ..options })
            }),
            Menu::Mode => choices(self.saved.mode, Action::SetMode),
        };
        let height = choices.len() as f32 * MENU_ROW_HEIGHT + 8.0;
        let area = Rect::new(corner.x, corner.y - height, MENU_WIDTH, height);
        ui.fill(area, 8.0, PANEL);
        ui.outline(area, 8.0, SEGMENT);
        let mut action = None;
        for (i, choice) in choices.into_iter().enumerate() {
            let top = area.min.y + 4.0 + i as f32 * MENU_ROW_HEIGHT;
            let row = Rect::new(area.min.x + 4.0, top, MENU_WIDTH - 8.0, MENU_ROW_HEIGHT);
            let response = ui.button(row, row);
            if choice.chosen {
                ui.fill(row, 6.0, SEGMENT);
            } else if response.hovered || response.pressed {
                ui.fill(row, 6.0, HOVER);
            }
            let (left, y) = (row.min.x + 10.0, row.centre().y);
            let style = Style {
                colour: TEXT,
                ..SMALL
            };
            ui.text(&choice.title, left, y, Align::Left, 72.0, style);
            let style = Style::new(11.0, Weight::Regular, MUTED);
            let width = row.max.x - left - 82.0;
            ui.text(&choice.help, left + 74.0, y, Align::Left, width, style);
            if response.clicked {
                action = Some(choice.action);
            }
        }
        if ui.mouse.click.is_some() {
            self.menu = None;
        }
        action
    }

    fn view_controls(&mut self, ui: &mut Ui, area: Rect, seconds: f32) -> Option<Action> {
        let mut action = None;
        let y = area.min.y + CONTROL_ROWS[1];
        let mut x = area.min.x + PADDING;

        let file = match &self.saved.look {
            Look::File(path) => path.file_stem().unwrap_or_default().to_string_lossy(),
            _ => "Other…".into(),
        };
        let file_width = ui.width(&file, SMALL).min(110.0);
        let options = [
            ("Default look", None, Action::SetLook(Look::Stock)),
            ("My Rhythia", None, Action::SetLook(Look::Current)),
            (&*file, Some(file_width), Action::Pick(Pick::Settings)),
        ];
        let chosen = match self.saved.look {
            Look::Stock => 0,
            Look::Current => 1,
            Look::File(_) => 2,
        };
        let widths = options
            .each_ref()
            .map(|(name, width, _)| width.unwrap_or_else(|| ui.width(name, SMALL)) + 24.0);
        let track = Rect::new(x, y - 16.0, widths.iter().sum::<f32>() + 4.0, 32.0);
        ui.fill(track, 8.0, TRACK);
        ui.outline(track, 8.0, BORDER);

        let chosen_left = track.min.x + 2.0 + widths[..chosen].iter().sum::<f32>();
        let target = [chosen_left, chosen_left + widths[chosen]];
        let light = self.animation.look.get_or_insert(target);
        approach(&mut light[0], target[0], seconds);
        approach(&mut light[1], target[1], seconds);
        let light = Rect::new(light[0], y - 14.0, light[1] - light[0], 28.0);
        ui.fill(light, 6.0, SEGMENT);
        let mut left = track.min.x + 2.0;
        for (i, ((name, _, choose), width)) in options.into_iter().zip(widths).enumerate() {
            let option = Rect::new(left, y - 14.0, width, 28.0);
            let response = ui.button(option, option);
            let bright = i == chosen || response.hovered || response.pressed;
            let style = Style {
                colour: if bright { TEXT } else { MUTED },
                ..SMALL
            };
            let centre = option.centre().x;
            ui.text(name, centre, y, Align::Centre, width - 20.0, style);
            // The last can be chosen again, for a different file.
            if response.clicked && (i != chosen || i == 2) {
                action = Some(choose);
            }
            left += width;
        }
        x = track.max.x + 20.0;

        // A switch.
        let label_width = ui.width("HUD", SMALL);
        let left = x + label_width + 8.0;
        let whole = Rect {
            min: Vec2::new(x, y - 16.0),
            max: Vec2::new(left + SWITCH_WIDTH, y + 16.0),
        };
        let response = ui.button(whole, whole);
        if response.clicked {
            action = Some(Action::ToggleHud);
        }
        let bright = response.hovered || response.pressed;
        let style = Style {
            colour: if bright { TEXT } else { MUTED },
            ..SMALL
        };
        ui.text("HUD", x, y, Align::Left, label_width + 1.0, style);
        let on = &mut self.animation.hud;
        approach(on, f32::from(self.saved.show_hud), seconds);
        switch(ui, left, y, *on);

        // The one button that stands out, with a menu for what it does.
        let whole = Rect::new(area.max.x - PADDING - 144.0, y - 18.0, 144.0, 36.0);
        let middle = whole.max.x - 34.0;
        let main = Rect {
            max: Vec2::new(middle, whole.max.y),
            ..whole
        };
        let arrow = Rect {
            min: Vec2::new(middle, whole.min.y),
            ..whole
        };
        let mode = self.saved.mode;
        let is_recording = mode == Mode::Record && self.recording.is_some();
        let (text, enabled) = match mode {
            _ if self.play_when_ready => ("Loading…".to_owned(), true),
            _ if is_recording => ("Recording…".to_owned(), false),
            mode => (title(mode), self.can_play()),
        };
        let (colour, text_colour) = if enabled {
            (TEXT, BACKGROUND)
        } else {
            (SEGMENT, FAINT)
        };
        ui.fill(whole, 6.0, colour);
        for (part, is_main) in [(main, true), (arrow, false)] {
            if is_main && !enabled {
                continue;
            }
            let response = ui.button(part, part);
            if response.clicked {
                if is_main {
                    action = Some(Action::Play);
                } else {
                    let corner = Vec2::new(whole.max.x - MENU_WIDTH, whole.min.y - 6.0);
                    self.menu = Some((Menu::Mode, corner));
                }
            }
            if response.hovered || response.pressed {
                let shade = BACKGROUND.with_w(if response.pressed { 0.18 } else { 0.08 });
                ui.fill(part.shrink(2.0), 5.0, shade);
            }
        }
        let line = Rect::new(middle, whole.min.y + 9.0, 1.0, 18.0);
        ui.fill(line, 0.0, text_colour.with_w(0.25));
        let style = Style::new(13.0, Weight::SemiBold, text_colour);
        ui.text(&text, main.centre().x, y, Align::Centre, 100.0, style);
        let style = Style::new(8.0, Weight::Regular, text_colour);
        ui.text("▼", arrow.centre().x, y, Align::Centre, 20.0, style);
        action
    }
}

/// Something in a menu.
struct Choice {
    title: String,
    help: String,
    chosen: bool,
    action: Action,
}

fn choices<T: ValueEnum + PartialEq>(chosen: T, choose: impl Fn(T) -> Action) -> Vec<Choice> {
    let all = T::value_variants().iter();
    all.map(|option| {
        let value = option.to_possible_value();
        let help = value.and_then(|value| value.get_help().map(ToString::to_string));
        Choice {
            title: title(option.clone()),
            help: help.unwrap_or_default(),
            chosen: *option == chosen,
            action: choose(option.clone()),
        }
    })
    .collect()
}

/// What an option is called, with a capital letter.
fn title(option: impl ValueEnum) -> String {
    let name = name(option);
    let mut letters = name.chars();
    let first = letters.next().map(|letter| letter.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn titles<T: ValueEnum>() -> Vec<String> {
    let all = T::value_variants().iter();
    all.map(|option| title(option.clone())).collect()
}

/// The colour of a difficulty, except that the hardest is lighter as it would
/// be too dark to stand out.
fn bright_difficulty(level: u8) -> Vec4 {
    let colour = theme::difficulty(level);
    colour.lerp(TEXT, if level == 5 { 0.5 } else { 0.0 })
}

/// Like in the game, panels are in the colour of their difficulty, and the
/// selected one is the brightest.
fn view_row(ui: &mut Ui, entry: &Entry, row: Rect, selected: bool, response: Response) {
    let colour = theme::difficulty(entry.difficulty);
    let (border, inside) = if selected {
        (bright_difficulty(entry.difficulty), 0.5)
    } else if response.hovered || response.pressed {
        (PANEL.lerp(colour, 0.7), 0.3)
    } else {
        (PANEL.lerp(colour, 0.45), 0.2)
    };
    ui.fill(row, 6.0, border);
    let width = if selected { 2.0 } else { 1.0 };
    let middle = PANEL.lerp(colour, inside);
    ui.fill(row.shrink(width), 6.0 - width, middle);

    let (left, right) = (row.min.x + 10.0, row.max.x - 10.0);
    let [upper, lower] = [row.min.y + 16.0, row.min.y + 33.0];
    ui.text(&entry.title, left, upper, Align::Left, right - left, BODY);
    let details = Style::new(11.0, Weight::Regular, middle.lerp(TEXT, 0.75));
    let number = match entry.star_rating {
        Some(stars) => format!("{stars:.2} ★"),
        None => format_length(entry.length_ms),
    };
    ui.text(&number, right, lower, Align::Right, 80.0, details);
    let width = right - left - ui.width(&number, details) - 12.0;
    let names = [&*entry.mappers, &*entry.difficulty_name];
    let names: Vec<_> = names.into_iter().filter(|name| !name.is_empty()).collect();
    let names = names.join("   ");
    ui.text(&names, left, lower, Align::Left, width, details);
}

fn format_length(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(format_length(0), "0:00");
        assert_eq!(format_length(125_999), "2:05");
    }

    #[test]
    fn animations_arrive() {
        let mut value = 0.0;
        approach(&mut value, 10.0, 0.05);
        assert!((6.0..7.0).contains(&value));
        for _ in 0..20 {
            approach(&mut value, 10.0, 0.05);
        }
        assert_eq!(value, 10.0);
    }
}
