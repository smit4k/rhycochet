//! What the launcher looks like: maps on the left, the selected one in the
//! middle and options for it on the right.

use clap::ValueEnum;
use glam::{Vec2, Vec4};

use super::panel::Tab;
use super::widgets::{Handle, LABEL, SMALL, VALUE, big_button, text_button, timeline};
use super::{Action, Launcher, Look, Mode, Pick};
use crate::changes::Changes;
use crate::library::Entry;
use crate::settings::name;
use crate::ui::theme::{
    self, BACKGROUND, BORDER, FAINT, HOVER, MUTED, PANEL, RED, SEGMENT, TEXT, TRACK,
};
use crate::ui::{Align, Mouse, Rect, Response, Style, Ui, Weight};

const MAPS_WIDTH: f32 = 284.0;
const MAPS_TOP: f32 = 110.0;
const MAPS_BOTTOM: f32 = 52.0;
const ROW_HEIGHT: f32 = 60.0;
const OPTIONS_WIDTH: f32 = 292.0;
/// In smaller windows there is a button to show the options.
const WIDE: f32 = 1100.0;
const HEADER_HEIGHT: f32 = 84.0;
const CONTROLS_HEIGHT: f32 = 128.0;
/// Between the controls and the sides of the middle.
const MARGIN: f32 = 24.0;
/// How tall the panel for a recording is.
const RECORDING_HEIGHT: f32 = 48.0;
/// Between messages and the sides of the preview.
const PADDING: f32 = 16.0;
/// The least of a map that can be chosen to play.
const SHORTEST_MS: u32 = 1000;

impl Launcher {
    /// Lays out a frame. Returns what was clicked, and the size in pixels of
    /// the preview.
    pub(super) fn view(&mut self, ui: &mut Ui, size: Vec2) -> (Option<Action>, [u32; 2]) {
        let is_wide = size.x >= WIDE;
        let right = if is_wide || self.show_options {
            size.x - OPTIONS_WIDTH
        } else {
            self.menu = None;
            size.x
        };
        let width = right - MAPS_WIDTH;
        let preview_height = size.y - HEADER_HEIGHT - CONTROLS_HEIGHT;
        let preview = Rect::new(MAPS_WIDTH, HEADER_HEIGHT, width, preview_height);
        let pixels = ui.picture(preview);

        // Nothing else can be used while a menu or the settings are open.
        let mouse = ui.mouse;
        let (menu, tab) = (self.menu, self.tab);
        if menu.is_some() || tab.is_some() {
            ui.mouse = Mouse::default();
        }
        self.tip = None;
        let mut action = self.view_maps(ui, size.y);
        let header = Rect::new(MAPS_WIDTH, 0.0, width, HEADER_HEIGHT);
        self.view_header(ui, header, !is_wide);
        action = self.view_messages(ui, preview).or(action);
        let controls = Rect::new(MAPS_WIDTH, preview.max.y, width, CONTROLS_HEIGHT);
        action = self.view_controls(ui, controls).or(action);
        if right < size.x {
            let options = Rect::new(right, 0.0, OPTIONS_WIDTH, size.y);
            action = self.view_options(ui, options).or(action);
        }
        ui.mouse = mouse;
        if menu.is_some() {
            action = self.view_menu(ui, size.y).or(action);
        }
        self.view_tip(ui, right - 10.0);
        if let Some(tab) = tab {
            action = self.view_settings(ui, size, tab).or(action);
        }

        if self.dragging_file {
            let window = Rect::new(0.0, 0.0, size.x, size.y);
            ui.fill(window, 0.0, BACKGROUND.with_w(0.85));
            ui.outline(window.shrink(12.0), 10.0, MUTED);
            let style = Style::new(16.0, Weight::SemiBold, TEXT);
            let text = "Drop a map, replays, or a Rhythia skin or settings";
            let middle = window.centre();
            ui.text(text, middle.x, middle.y, Align::Centre, size.x, style);
        }
        (action, pixels)
    }

    fn view_maps(&mut self, ui: &mut Ui, height: f32) -> Option<Action> {
        let mut action = None;
        ui.fill(Rect::new(0.0, 0.0, MAPS_WIDTH, height), 0.0, PANEL);
        ui.fill(Rect::new(MAPS_WIDTH - 1.0, 0.0, 1.0, height), 0.0, BORDER);
        ui.logo(Rect::new(18.0, 19.0, 22.0, 22.0));
        let title = Style::new(16.0, Weight::SemiBold, TEXT);
        ui.text("rhycochet", 50.0, 30.0, Align::Left, 200.0, title);
        self.view_search(ui, Rect::new(14.0, 60.0, MAPS_WIDTH - 28.0, 38.0));

        let list_height = height - MAPS_TOP - MAPS_BOTTOM;
        let list = Rect::new(0.0, MAPS_TOP, MAPS_WIDTH - 1.0, list_height);
        let found = &self.found;
        let selected = self.selected.as_ref().map(|selected| &selected.entry.path);
        if std::mem::take(&mut self.show_selected)
            && let Some(i) = found.iter().position(|entry| Some(&entry.path) == selected)
        {
            let top = i as f32 * ROW_HEIGHT;
            self.maps_scroll.show(top, ROW_HEIGHT, list_height);
        }
        ui.clip = list;
        let content_height = found.len() as f32 * ROW_HEIGHT;
        self.maps_scroll.update(ui, list, content_height);
        let scroll = self.maps_scroll.position;
        let first = (scroll / ROW_HEIGHT) as usize;
        let count = (list_height / ROW_HEIGHT) as usize + 2;
        for (i, entry) in found.iter().enumerate().skip(first).take(count) {
            let top = MAPS_TOP + i as f32 * ROW_HEIGHT - scroll;
            let row = Rect::new(8.0, top, MAPS_WIDTH - 18.0, ROW_HEIGHT);
            let response = ui.button(row);
            let selected = Some(&entry.path) == selected;
            if response.clicked && !selected {
                action = Some(Action::Select(entry.path.clone()));
            }
            view_row(ui, entry, i, row, selected, response);
        }
        if found.is_empty() {
            let text = if self.query.is_empty() {
                "No maps yet"
            } else {
                "No maps found"
            };
            let (x, y) = (MAPS_WIDTH / 2.0, MAPS_TOP + 32.0);
            ui.text(text, x, y, Align::Centre, 260.0, LABEL);
        }
        ui.clip = Rect::EVERYWHERE;

        let top = height - MAPS_BOTTOM;
        ui.fill(Rect::new(0.0, top, MAPS_WIDTH - 1.0, 1.0), 0.0, BORDER);
        let middle = top + MAPS_BOTTOM / 2.0;
        if text_button(ui, "Open a file", 18.0, middle, Align::Left) {
            action = Some(Action::Pick(Pick::Map));
        }
        if text_button(ui, "Settings", MAPS_WIDTH - 18.0, middle, Align::Right) {
            self.tab = Some(Tab::Graphics);
        }
        action
    }

    /// Typing always goes here, so it doesn't have to be clicked first.
    fn view_search(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, 9.0, TRACK);
        ui.outline(area, 9.0, BORDER);
        let (x, y) = (area.min.x + 13.0, area.centre().y);
        let width = area.size().x - 26.0;
        if self.query.is_empty() {
            let text = match self.entries().count() {
                1 => "Type to search 1 map".to_owned(),
                count => format!("Type to search {count} maps"),
            };
            let style = Style {
                colour: FAINT,
                ..LABEL
            };
            ui.text(&text, x, y, Align::Left, width, style);
        } else {
            ui.text(&self.query, x, y, Align::Left, width, VALUE);
            let end = x + ui.width(&self.query, VALUE).min(width) + 1.0;
            ui.fill(Rect::new(end, y - 8.0, 1.0, 16.0), 0.0, TEXT);
        }
    }

    fn view_header(&mut self, ui: &mut Ui, area: Rect, has_button: bool) {
        let mut right = area.max.x - MARGIN;
        if has_button {
            let text = if self.show_options {
                "Hide options"
            } else {
                "Options"
            };
            if text_button(ui, text, right, area.centre().y, Align::Right) {
                self.show_options ^= true;
            }
            right -= ui.width(text, LABEL) + 20.0;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        let entry = &selected.entry;
        let mut x = area.min.x + MARGIN;
        let title = Style::new(19.0, Weight::SemiBold, TEXT);
        ui.text(&entry.title, x, 30.0, Align::Left, right - x, title);

        let mut details = Vec::new();
        let difficulty = Style {
            weight: Weight::Medium,
            colour: bright_difficulty(entry.difficulty),
            ..LABEL
        };
        details.push((entry.difficulty_name.clone(), difficulty));
        if let Some(stars) = entry.star_rating {
            details.push((format!("{stars:.2} ★"), LABEL));
        }
        details.push((format_length(entry.length_ms), LABEL));
        details.push((format!("{} notes", selected.map.notes.len()), LABEL));
        if !entry.mappers.is_empty() {
            details.push((format!("Mapped by {}", entry.mappers), LABEL));
        }
        for (text, style) in details {
            if text.is_empty() || x >= right {
                continue;
            }
            ui.text(&text, x, 58.0, Align::Left, right - x, style);
            x += ui.width(&text, style) + 16.0;
        }
    }

    /// Where it is playing and which part of it to play, and the buttons to do
    /// so.
    fn view_controls(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let (left, right) = (area.min.x + MARGIN, area.max.x - MARGIN);
        let changes = self.changes();
        let length_ms = self.selected.as_ref().map_or(0, |s| s.length_ms());
        if length_ms > SHORTEST_MS {
            let y = area.min.y + 31.0;
            let end_ms = changes.end_ms.unwrap_or(length_ms).min(length_ms);
            let is_cut = changes.start_ms > 0 || changes.end_ms.is_some();
            let style = if is_cut { VALUE } else { LABEL };
            let times = [changes.start_ms, end_ms].map(format_length);
            let widths = times.each_ref().map(|time| ui.width(time, style));
            ui.text(&times[0], left, y, Align::Left, 60.0, style);
            ui.text(&times[1], right, y, Align::Right, 60.0, style);

            // It stays the same size for as long as an end is being dragged.
            let time_width = widths[0].max(widths[1]).max(ui.width("0:00", style));
            let x = left + time_width + 16.0;
            let width = right - time_width - 16.0 - x;
            let part = |ms: f64| (ms / f64::from(length_ms)) as f32;
            let ends = [changes.start_ms, end_ms].map(|ms| part(ms.into()));
            let now = part(changes.song_ms(self.preview_ms()));
            match timeline(ui, x, y, width, ends, now, &mut self.grab) {
                Some((Handle::Now, part)) => {
                    action = Some(Action::Seek(f64::from(part) * f64::from(length_ms)));
                }
                Some((which, part)) => {
                    let changed = with_end(changes, which, part, length_ms);
                    if changed != changes {
                        action = Some(Action::SetChanges(changed));
                    }
                }
                None => {}
            }
        }

        let top = area.min.y + 62.0;
        let watch = Rect::new(right - 124.0, top, 124.0, 44.0);
        let record = Rect::new(watch.min.x - 110.0, top, 100.0, 44.0);
        for (mode, place, name) in [
            (Mode::Record, record, "Record"),
            (Mode::Watch, watch, "Watch"),
        ] {
            let is_recording = mode == Mode::Record && self.recording.is_some();
            let text = if self.play_when_ready == Some(mode) {
                "Loading…"
            } else {
                name
            };
            let enabled = self.can_play() && !is_recording;
            if big_button(ui, place, text, mode == Mode::Watch, enabled) {
                action = Some(Action::Play(mode));
            }
        }
        if self.can_play() {
            let style = Style {
                colour: FAINT,
                ..LABEL
            };
            let (y, width) = (record.centre().y, record.min.x - left - 16.0);
            if width > 80.0 {
                ui.text(&self.summary(), left, y, Align::Left, width, style);
            }
        }
        action
    }

    /// What there is to watch or record.
    fn summary(&self) -> String {
        let replays = self.replays();
        let changes = self.changes();
        let mut parts = vec![match &replays[..] {
            [] => format!("{} dance", title(self.saved.dance.style)),
            [replay] => format!("Replay by {}", replay.player),
            several => format!("Knockout with {} players", several.len()),
        }];
        if replays.is_empty() {
            if changes.speed != 1.0 {
                parts.push(format!("{:.2}×", changes.speed));
            }
            let mods: Vec<_> = changes.mods.iter().map(title).collect();
            if !mods.is_empty() {
                parts.push(mods.join(", "));
            }
        }
        if changes.start_ms > 0 || changes.end_ms.is_some() {
            let length_ms = self.selected.as_ref().map_or(0, |s| s.length_ms());
            let end_ms = changes.end_ms.unwrap_or(length_ms).min(length_ms);
            let length_ms = changes.played_ms(end_ms.into()) as u32;
            parts.push(format!("{} long", format_length(length_ms)));
        }
        parts.join("  ·  ")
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
            if text_button(ui, button, centre.x, centre.y + 18.0, Align::Centre) {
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
            const LINE_HEIGHT: f32 = 16.0;
            let style = Style::new(12.0, Weight::Regular, colour);
            let max_width = area.size().x - 2.0 * PADDING - 16.0;
            let lines: Vec<_> = text.lines().collect();
            let widths = lines.iter().map(|line| ui.width(line, style));
            let width = widths.fold(0.0, f32::max).min(max_width) + 16.0;
            let height = 24.0 + LINE_HEIGHT * lines.len().saturating_sub(1) as f32;
            let left = area.min.x + PADDING;
            let mut back = Rect::new(left, bottom - 12.0 - height, width, height);
            let y = back.min.y + 12.0;
            let button = "Find ffmpeg.exe";
            let offers_ffmpeg = self.needs_ffmpeg && self.error.is_none();
            if offers_ffmpeg {
                back.max.x += ui.width(button, LABEL) + 24.0;
            }
            ui.fill(back, 6.0, PANEL.with_w(0.85));
            for (i, line) in lines.iter().enumerate() {
                let y = y + LINE_HEIGHT * i as f32;
                ui.text(line, left + 8.0, y, Align::Left, max_width, style);
            }
            if offers_ffmpeg && text_button(ui, button, left + width + 10.0, y, Align::Left) {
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
            if text_button(ui, name, right, y, Align::Right) {
                action = Some(does);
            }
            right -= ui.width(name, LABEL) + 24.0;
        }
        ui.text(&detail, right, y, Align::Right, 160.0, SMALL);
        right -= ui.width(&detail, SMALL) + 16.0;
        let left = back.min.x + 14.0;
        ui.text(&text, left, y, Align::Left, right - left, VALUE);
        if let Some(part) = part {
            let width = back.size().x - 28.0;
            let track = Rect::new(left, back.max.y - 11.0, width, 3.0);
            ui.fill(track, 1.5, SEGMENT);
            let filled = Rect::new(left, track.min.y, width * part, 3.0);
            ui.fill(filled, 1.5, TEXT);
        }
        action
    }
}

/// Moves the start or end to part of the way through a map.
fn with_end(mut changes: Changes, which: Handle, part: f32, length_ms: u32) -> Changes {
    // It is easy to get back to the very start or end.
    let ms = match part {
        ..0.01 => 0,
        0.99.. => length_ms,
        _ => (part * length_ms as f32 / 100.0).round() as u32 * 100,
    };
    let last = length_ms.saturating_sub(SHORTEST_MS);
    match which {
        Handle::Start => {
            let end_ms = changes.end_ms.unwrap_or(length_ms);
            changes.start_ms = ms.min(end_ms.saturating_sub(SHORTEST_MS)).min(last);
        }
        Handle::End => {
            let ms = ms.max(changes.start_ms + SHORTEST_MS);
            changes.end_ms = (ms < length_ms).then_some(ms);
        }
        Handle::Now => {}
    }
    changes
}

/// What an option is called, with a capital letter.
pub(super) fn title(option: impl ValueEnum) -> String {
    let name = name(option).replace('-', " ");
    let mut letters = name.chars();
    let first = letters.next().map(|letter| letter.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// The colour of a difficulty, except that the hardest is lighter as it would
/// be too dark to stand out.
fn bright_difficulty(level: u8) -> Vec4 {
    let colour = theme::difficulty(level);
    colour.lerp(TEXT, if level == 5 { 0.5 } else { 0.0 })
}

/// A map in the list, with a strip in the colour of its difficulty.
fn view_row(ui: &mut Ui, entry: &Entry, id: usize, row: Rect, selected: bool, response: Response) {
    let light = ui.ease(("map", id), f32::from(response.hovered || response.pressed));
    let on = ui.ease(("map on", id), f32::from(selected));
    ui.fill(row, 9.0, HOVER.with_w(HOVER.w * light * (1.0 - on)));
    ui.fill(row, 9.0, SEGMENT.with_w(on));
    let gap = 12.0 - 4.0 * on;
    let strip = Rect::new(
        row.min.x + 8.0,
        row.min.y + gap,
        3.0,
        row.size().y - 2.0 * gap,
    );
    let colour = bright_difficulty(entry.difficulty);
    ui.fill(strip, 1.5, colour.with_w(0.8 + 0.2 * on));

    let (left, right) = (row.min.x + 20.0, row.max.x - 12.0);
    let [upper, lower] = [row.min.y + 20.0, row.min.y + 41.0];
    let number = match entry.star_rating {
        Some(stars) => format!("{stars:.2} ★"),
        None => format_length(entry.length_ms),
    };
    ui.text(&number, right, upper, Align::Right, 80.0, SMALL);
    let width = right - left - ui.width(&number, SMALL) - 10.0;
    let style = Style::new(13.5, Weight::Medium, TEXT);
    ui.text(&entry.title, left, upper, Align::Left, width, style);
    let names = match (&*entry.difficulty_name, &*entry.mappers) {
        (difficulty, "") => difficulty.to_owned(),
        ("", mappers) => format!("by {mappers}"),
        (difficulty, mappers) => format!("{difficulty} by {mappers}"),
    };
    ui.text(&names, left, lower, Align::Left, right - left, SMALL);
}

pub(super) fn format_length(ms: u32) -> String {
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
    fn choosing_part_of_a_map() {
        let whole = Changes::default();
        let from_middle = with_end(whole, Handle::Start, 0.5, 60_000);
        assert_eq!((from_middle.start_ms, from_middle.end_ms), (30_000, None));
        // They can't pass each other.
        let short = with_end(from_middle, Handle::End, 0.2, 60_000);
        assert_eq!((short.start_ms, short.end_ms), (30_000, Some(31_000)));
        assert_eq!(with_end(short, Handle::Start, 0.9, 60_000).start_ms, 30_000);
        assert_eq!(with_end(whole, Handle::Start, 1.0, 60_000).start_ms, 59_000);
        // Back to all of it.
        let whole_again = with_end(
            with_end(short, Handle::Start, 0.005, 60_000),
            Handle::End,
            0.995,
            60_000,
        );
        assert_eq!(whole_again, whole);
    }
}
