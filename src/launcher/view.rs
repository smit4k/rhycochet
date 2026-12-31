//! What the launcher looks like: maps on the left, and the selected one on the
//! right with the options for it below.

use clap::ValueEnum;
use glam::Vec2;

use super::panel::Tab;
use super::widgets::{Handle, LABEL, RADIUS, SMALL, VALUE, big_button, row, text_button, timeline};
use super::{Action, Launcher, Look, Mode, Pick};
use crate::changes::Changes;
use crate::library::Entry;
use crate::settings::name;
use crate::ui::theme::{self, BACKGROUND, BORDER, MUTED, PANEL, RED, TEXT, TRACK};
use crate::ui::{Align, Mouse, Rect, Response, Style, Ui};

/// Between things and the sides of what they are in.
pub(super) const MARGIN: f32 = 20.0;
/// How wide the list of maps can be. It is this part of the window in between.
const MAPS_WIDTH: [f32; 2] = [300.0, 480.0];
const MAPS_PART: f32 = 0.3125;
/// Above the list is what is being searched for, and below it some buttons.
pub(super) const SEARCH_HEIGHT: f32 = 48.0;
const FOOTER_HEIGHT: f32 = 44.0;
const ROW_HEIGHT: f32 = 33.0;
/// Above the first map and below the last.
const LIST_PADDING: f32 = 6.0;
const STARS_WIDTH: f32 = 36.0;
const DIFFICULTY_WIDTH: f32 = 90.0;

/// Below the preview.
const TIMELINE_HEIGHT: f32 = 30.0;
const HEADER_HEIGHT: f32 = 70.0;
const TABS_HEIGHT: f32 = 34.0;
/// There is room for this much of the options, unless that would leave less than
/// this part of the window for the preview.
const OPTIONS_HEIGHT: f32 = 238.0;
const LEAST_PREVIEW: f32 = 0.4;
/// How tall the panel for a recording is.
const RECORDING_HEIGHT: f32 = 48.0;
/// Between messages and the sides of the preview.
const PADDING: f32 = 16.0;
/// The least of a map that can be chosen to play.
const SHORTEST_MS: u32 = 1000;

impl Launcher {
    /// Lays out a frame. Returns what was clicked, and the size in pixels of
    /// the preview if it can be seen.
    pub(super) fn view(&mut self, ui: &mut Ui, size: Vec2) -> (Option<Action>, Option<[u32; 2]>) {
        let (action, pixels) = match self.tab {
            Some(tab) => (self.view_settings(ui, size, tab), None),
            None => {
                let (action, pixels) = self.view_main(ui, size);
                (action, Some(pixels))
            }
        };
        if self.dragging_file {
            let window = Rect::new(0.0, 0.0, size.x, size.y);
            ui.fill(window, 0.0, BACKGROUND.with_w(0.85));
            ui.outline(window.shrink(12.0), RADIUS, MUTED);
            let style = Style::new(16.0, TEXT);
            let text = "Drop a map, replays, or a Rhythia skin or settings";
            let middle = window.centre();
            ui.text(text, middle.x, middle.y, Align::Centre, size.x, style);
        }
        (action, pixels)
    }

    fn view_main(&mut self, ui: &mut Ui, size: Vec2) -> (Option<Action>, [u32; 2]) {
        let maps_width = maps_width(size.x);
        let width = size.x - maps_width;
        let preview = Rect::new(maps_width, 0.0, width, preview_height(width, size.y));
        let pixels = ui.picture(preview);

        // Nothing else can be used while a menu is open.
        let mouse = ui.mouse;
        let menu = self.menu;
        if menu.is_some() {
            ui.mouse = Mouse::default();
        }
        self.tip = None;
        let mut action = self.view_maps(ui, Rect::new(0.0, 0.0, maps_width, size.y));
        action = self.view_messages(ui, preview).or(action);
        let mut top = preview.max.y;
        let mut take = |height: f32| {
            let place = Rect::new(maps_width, top, width, height);
            top += height;
            place
        };
        action = self.view_timeline(ui, take(TIMELINE_HEIGHT)).or(action);
        action = self.view_header(ui, take(HEADER_HEIGHT)).or(action);
        action = self.view_tabs(ui, take(TABS_HEIGHT)).or(action);
        let options = Rect {
            min: Vec2::new(maps_width, top),
            max: size,
        };
        action = self.view_options(ui, options).or(action);
        ui.mouse = mouse;
        if menu.is_some() {
            action = self.view_menu(ui, size).or(action);
        }
        self.view_tip(ui, size);
        (action, pixels)
    }

    fn view_maps(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let Vec2 {
            x: width,
            y: height,
        } = area.size();
        ui.fill(area, 0.0, PANEL);
        self.view_search(ui, Rect::new(0.0, 0.0, width, SEARCH_HEIGHT));

        let list_height = height - SEARCH_HEIGHT - FOOTER_HEIGHT;
        let list = Rect::new(0.0, SEARCH_HEIGHT, width - 1.0, list_height);
        let found = &self.found;
        let selected = self.selected.as_ref().map(|selected| &selected.entry.path);
        if std::mem::take(&mut self.show_selected)
            && let Some(i) = found.iter().position(|entry| Some(&entry.path) == selected)
        {
            let top = i as f32 * ROW_HEIGHT;
            let height = ROW_HEIGHT + 2.0 * LIST_PADDING;
            self.maps_scroll.show(top, height, list_height);
        }
        ui.clip = list;
        let content_height = found.len() as f32 * ROW_HEIGHT + 2.0 * LIST_PADDING;
        let scroll = self.maps_scroll.position;
        let first = ((scroll - LIST_PADDING).max(0.0) / ROW_HEIGHT) as usize;
        let count = (list_height / ROW_HEIGHT) as usize + 2;
        for (i, entry) in found.iter().enumerate().skip(first).take(count) {
            let top = list.min.y + LIST_PADDING + i as f32 * ROW_HEIGHT - scroll;
            let row = Rect::new(0.0, top, list.size().x, ROW_HEIGHT);
            let response = ui.button(row);
            let selected = Some(&entry.path) == selected;
            if response.clicked && !selected {
                action = Some(Action::Select(entry.path.clone()));
            }
            view_map(ui, entry, i, row, selected, response);
        }
        self.maps_scroll.update(ui, list, content_height);
        if found.is_empty() {
            let text = if self.query.text().is_empty() {
                "No maps yet"
            } else {
                "No maps found"
            };
            let y = list.min.y + LIST_PADDING + ROW_HEIGHT / 2.0;
            ui.text(text, MARGIN, y, Align::Left, width - 2.0 * MARGIN, LABEL);
        }
        ui.clip = Rect::EVERYWHERE;

        let top = height - FOOTER_HEIGHT;
        ui.fill(Rect::new(0.0, top, width, 1.0), 0.0, BORDER);
        ui.fill(Rect::new(width - 1.0, 0.0, 1.0, height), 0.0, BORDER);
        let middle = top + FOOTER_HEIGHT / 2.0;
        if text_button(ui, "Open a file", MARGIN, middle, Align::Left) {
            action = Some(Action::Pick(Pick::Map));
        }
        if text_button(ui, "Settings", width - MARGIN, middle, Align::Right) {
            self.tab = Some(Tab::Graphics);
        }
        action
    }

    /// Typing always goes here, so it doesn't have to be clicked first.
    fn view_search(&mut self, ui: &mut Ui, area: Rect) {
        let line = Rect::new(area.min.x, area.max.y - 1.0, area.size().x, 1.0);
        ui.fill(line, 0.0, BORDER);
        if ui.mouse.click.is_some() {
            self.query.deselect();
        }
        let hint = match self.entries().count() {
            1 => "Search 1 map".to_owned(),
            count => format!("Search {count} maps"),
        };
        let mut inside = area;
        inside.min.x += MARGIN;
        inside.max.x -= MARGIN;
        self.query.view(ui, inside, &hint);
    }

    /// Where it is playing, and which part of it to play.
    fn view_timeline(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        ui.fill(area, 0.0, PANEL);
        let changes = self.changes();
        let length_ms = self.selected.as_ref().map_or(0, |s| s.length_ms());
        if length_ms <= SHORTEST_MS {
            return None;
        }
        let (left, right, y) = (area.min.x + MARGIN, area.max.x - MARGIN, area.centre().y);
        let end_ms = changes.end_ms.unwrap_or(length_ms).min(length_ms);
        let is_cut = changes.start_ms > 0 || changes.end_ms.is_some();
        let colour = if is_cut { TEXT } else { MUTED };
        let style = Style { colour, ..SMALL };
        let times = [changes.start_ms, end_ms].map(format_length);
        ui.text(&times[0], left, y, Align::Left, 60.0, style);
        ui.text(&times[1], right, y, Align::Right, 60.0, style);

        // It stays the same size for as long as an end is being dragged.
        let time_width = ui.width(&format_length(length_ms), style);
        let time_width = time_width.max(ui.width("0:00", style));
        let x = left + time_width + 14.0;
        let width = right - time_width - 14.0 - x;
        let part = |ms: f64| (ms / f64::from(length_ms)) as f32;
        let ends = [changes.start_ms, end_ms].map(|ms| part(ms.into()));
        let now = part(changes.song_ms(self.preview_ms()));
        match timeline(ui, x, y, width, ends, now, &mut self.grab)? {
            (Handle::Now, part) => Some(Action::Seek(f64::from(part) * f64::from(length_ms))),
            (which, part) => {
                let changed = with_end(changes, which, part, length_ms);
                (changed != changes).then_some(Action::SetChanges(changed))
            }
        }
    }

    /// What is selected, and the buttons to play it.
    fn view_header(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let (left, right) = (area.min.x + MARGIN, area.max.x - MARGIN);
        let top = area.min.y + 18.0;
        let watch = Rect::new(right - 98.0, top, 98.0, 38.0);
        let record = Rect::new(watch.min.x - 96.0, top, 88.0, 38.0);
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

        let Some(selected) = &self.selected else {
            return action;
        };
        let entry = &selected.entry;
        let right = record.min.x - MARGIN;
        let y = area.min.y + 27.0;
        let title = Style::new(20.0, TEXT);
        ui.text(&entry.title, left, y, Align::Left, right - left, title);

        let mut details = Vec::new();
        if let Some(stars) = entry.star_rating {
            details.push(format!("{stars:.2} stars"));
        }
        details.push(format!("{} notes", selected.map.notes.len()));
        if !entry.mappers.is_empty() {
            details.push(format!("mapped by {}", entry.mappers));
        }
        let mut details = details.join(", ");
        let (mut x, y) = (left, area.min.y + 50.0);
        if !entry.difficulty_name.is_empty() {
            let difficulty = Style {
                colour: theme::difficulty(entry.difficulty),
                ..LABEL
            };
            let name = &entry.difficulty_name;
            ui.text(name, x, y, Align::Left, right - x, difficulty);
            x += ui.width(name, difficulty);
            details.insert_str(0, ", ");
        }
        if x < right {
            ui.text(&details, x, y, Align::Left, right - x, LABEL);
        }
        action
    }

    /// Whether to watch a dance or replays.
    fn view_tabs(&self, ui: &mut Ui, area: Rect) -> Option<Action> {
        let mut action = None;
        let bottom = area.max.y;
        let line = Rect::new(area.min.x, bottom - 1.0, area.size().x, 1.0);
        ui.fill(line, 0.0, BORDER);
        let mut x = area.min.x + MARGIN;
        let y = area.centre().y;
        for (i, (name, does)) in [
            ("Dance", Action::Dance(self.saved.dance.style)),
            ("Replays", Action::ShowReplays),
        ]
        .into_iter()
        .enumerate()
        {
            let is_open = i == usize::from(self.shows_replays);
            let mut style = Style::new(15.0, MUTED);
            let width = ui.width(name, style);
            let place = Rect::new(x - 10.0, area.min.y, width + 20.0, area.size().y);
            let response = ui.button(place);
            let on = is_open || response.hovered || response.pressed;
            style.colour = MUTED.lerp(TEXT, ui.ease(("page", i), f32::from(on)));
            ui.text(name, x, y, Align::Left, width + 1.0, style);
            if is_open {
                ui.fill(Rect::new(x, bottom - 2.0, width, 2.0), 0.0, TEXT);
            }
            if response.clicked && !is_open {
                action = Some(does);
            }
            x += width + 20.0;
        }
        let right = area.max.x - MARGIN;
        let summary = self.summary();
        ui.text(&summary, right, y, Align::Right, right - x - 10.0, LABEL);
        action
    }

    /// What there is to watch or record, apart from what the options already say.
    fn summary(&self) -> String {
        let mut parts = Vec::new();
        match &self.replays()[..] {
            [] => {}
            [replay] => parts.push(format!("Replay by {}", replay.player)),
            several => parts.push(format!("Knockout with {} players", several.len())),
        }
        let changes = self.changes();
        if changes.start_ms > 0 || changes.end_ms.is_some() {
            let length_ms = self.selected.as_ref().map_or(0, |s| s.length_ms());
            let end_ms = changes.end_ms.unwrap_or(length_ms).min(length_ms);
            let length_ms = changes.played_ms(end_ms.into()) as u32;
            parts.push(format!("{} long", format_length(length_ms)));
        }
        parts.join(", ")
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
            let style = Style::new(16.0, TEXT);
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
            const LINE_HEIGHT: f32 = 17.0;
            let style = Style::new(13.0, colour);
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
            ui.fill(back, RADIUS, PANEL.with_w(0.92));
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
        ui.fill(back, RADIUS, PANEL.with_w(0.92));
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
            ui.fill(track, 1.5, TRACK);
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
pub fn title(option: impl ValueEnum) -> String {
    let name = name(option).replace('-', " ");
    let mut letters = name.chars();
    let first = letters.next().map(|letter| letter.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// How wide the list of maps is.
fn maps_width(window: f32) -> f32 {
    let [least, most] = MAPS_WIDTH;
    (window * MAPS_PART).clamp(least, most).round()
}

fn preview_height(width: f32, window: f32) -> f32 {
    let rest = TIMELINE_HEIGHT + HEADER_HEIGHT + TABS_HEIGHT + OPTIONS_HEIGHT;
    let height = (window - rest).max(window * LEAST_PREVIEW);
    height.min(width * 9.0 / 16.0).round()
}

/// A map in the list.
fn view_map(ui: &mut Ui, entry: &Entry, id: usize, area: Rect, selected: bool, response: Response) {
    let light = row(ui, ("map", id), area, selected, response);
    let light = if selected { 1.0 } else { light };
    let y = area.centre().y;
    let right = area.max.x + 1.0 - MARGIN;
    if let Some(stars) = entry.star_rating {
        ui.text(&format!("{stars:.2}"), right, y, Align::Right, 60.0, SMALL);
    }
    let left = right - STARS_WIDTH - DIFFICULTY_WIDTH;
    let style = Style {
        colour: theme::difficulty(entry.difficulty),
        ..SMALL
    };
    let name = &entry.difficulty_name;
    ui.text(name, left, y, Align::Left, DIFFICULTY_WIDTH - 6.0, style);
    let style = Style {
        colour: MUTED.lerp(TEXT, 0.65 + 0.35 * light),
        ..VALUE
    };
    let width = left - 14.0 - MARGIN;
    ui.text(&entry.title, MARGIN, y, Align::Left, width, style);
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
    fn everything_fits() {
        assert_eq!(maps_width(1280.0), 400.0);
        assert_eq!(preview_height(880.0, 760.0), 388.0);
        // It isn't any taller than a video.
        assert_eq!(preview_height(640.0, 2000.0), 360.0);
        for (width, height) in [(900.0, 480.0), (1280.0, 760.0), (2560.0, 1400.0)] {
            let right = width - maps_width(width);
            let preview = preview_height(right, height);
            assert!(right >= 560.0 && preview >= 0.39 * height, "{width}");
            let rest = height - preview - TIMELINE_HEIGHT - HEADER_HEIGHT - TABS_HEIGHT;
            assert!(rest >= 150.0, "{width}: {rest}");
        }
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
