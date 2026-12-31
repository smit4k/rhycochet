//! The panel on the right, for how the selected map is shown.

use clap::ValueEnum;
use glam::{Vec2, Vec4};

use super::saved::{LENGTHS, SIZES};
use super::view::title;
use super::widgets::{
    LABEL, SMALL, SWITCH_WIDTH, VALUE, chip, dropdown, segments, slider, switch, value_at,
};
use super::{Action, Launcher, Look, Menu, Pick, Watching};
use crate::changes::{Changes, Mod, Mods, SPEEDS};
use crate::dance::{Cursor, MAX_CURSORS, Options};
use crate::knockout::{Ranking, Rule};
use crate::render::player_colour;
use crate::ui::theme::{BORDER, FAINT, HOVER, MUTED, PANEL, SEGMENT, TEXT};
use crate::ui::{Align, Rect, Style, Ui, Weight};

const PADDING: f32 = 18.0;
const TOP: f32 = 14.0;
const TABS_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 38.0;
const LABEL_WIDTH: f32 = 62.0;
const VALUE_WIDTH: f32 = 54.0;
const HEADING_HEIGHT: f32 = 58.0;
const REPLAY_HEIGHT: f32 = 52.0;
const REPLAY_SPACING: f32 = 4.0;
/// Fewer than this are never scrolled.
const MIN_REPLAYS: f32 = 3.0;
const LINE_HEIGHT: f32 = 18.0;
const MENU_ROW_HEIGHT: f32 = 34.0;

const HINT: Style = Style::new(12.5, Weight::Regular, FAINT);

/// Where things go, each below the one before it.
struct Column {
    x: f32,
    y: f32,
    width: f32,
}

impl Column {
    fn take(&mut self, height: f32) -> Rect {
        let place = Rect::new(self.x, self.y, self.width, height);
        self.y += height;
        place
    }
}

/// The player's score on the selected map, or a replay from a file.
struct ReplayRow {
    id: Watching,
    accuracy: f64,
    /// Who played it or when.
    from: String,
    details: String,
}

impl Launcher {
    pub(super) fn view_options(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        ui.fill(area, 0.0, PANEL);
        ui.fill(Rect::new(area.min.x, 0.0, 1.0, area.max.y), 0.0, BORDER);
        let mut action = None;
        let scroll = self.options_scroll.position;
        let width = area.size().x - 2.0 * PADDING;
        let column = &mut Column {
            x: area.min.x + PADDING,
            y: TOP - scroll,
            width,
        };

        let tab = usize::from(self.shows_replays);
        let place = column.take(TABS_HEIGHT);
        let tabs = segments(ui, "tabs", place, &["Dance", "Replay"], Some(tab));
        match tabs.filter(|&clicked| clicked != tab) {
            Some(0) => action = Some(Action::Dance(self.saved.dance.style)),
            Some(_) => action = Some(Action::ShowReplays),
            None => {}
        }
        column.y += 8.0;
        let options = self.saved.dance;
        if self.shows_replays {
            action = self.view_replays(ui, column, area.size().y).or(action);
        } else {
            let style = title(options.style);
            self.view_dropdown(ui, column, Menu::Style, "Style", &style);
            if let Some(tag) = view_count(ui, column, "Tag", options.tag) {
                action = Some(Action::SetDance(Options { tag, ..options }));
            }
        }

        heading(ui, column, "Cursor");
        action = self.view_cursor(ui, column).or(action);
        heading(ui, column, "Song");
        action = self.view_changes(ui, column).or(action);
        heading(ui, column, "Look");
        action = self.view_look(ui, column).or(action);

        let content_height = column.y + scroll + TOP;
        self.options_scroll.update(ui, area, content_height);
        action
    }

    fn view_cursor(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let mut action = None;
        let options = self.saved.dance;
        // Everyone in a knockout has their own colour.
        let cursor = match options.cursor {
            Cursor::Rhythia => Cursor::Rhythia,
            _ if self.is_knockout() => Cursor::Solid,
            cursor => cursor,
        };
        self.view_dropdown(ui, column, Menu::Cursor, "Type", &title(cursor));

        // The game's own settings decide these for its cursor.
        let enabled = cursor != Cursor::Rhythia;
        let default = Options::default();
        let value = enabled.then(|| format!("{:.1}", options.size));
        let part = enabled.then(|| part_of(options.size, SIZES));
        if let Some(part) = view_slider(ui, column, "Size", part, value) {
            let size = value_at(part, SIZES, default.size);
            action = Some(Action::SetDance(Options { size, ..options }));
        }
        let value = enabled.then(|| format!("{:.1}×", options.length));
        let part = enabled.then(|| part_of(options.length, LENGTHS));
        if let Some(part) = view_slider(ui, column, "Trail", part, value) {
            let length = value_at(part, LENGTHS, default.length);
            action = Some(Action::SetDance(Options { length, ..options }));
        }
        if let Some(mirror) = view_count(ui, column, "Mirror", options.mirror) {
            action = Some(Action::SetDance(Options { mirror, ..options }));
        }
        action
    }

    fn view_changes(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        if self.is_replay() {
            column.y += 4.0;
            let lines = ["Speed, pitch and mods are the ones it", "was played with."];
            hint(ui, column, &lines);
            return None;
        }
        let mut action = None;
        let changes = self.saved.changes;
        let speeds = *SPEEDS.start()..*SPEEDS.end();
        for (name, value) in [("Speed", changes.speed), ("Pitch", changes.pitch)] {
            let part = Some(part_of(value, speeds.clone()));
            let text = Some(format!("{value:.2}×"));
            if let Some(part) = view_slider(ui, column, name, part, text) {
                let value = value_at(part, speeds.clone(), 1.0);
                let value = (value * 20.0).round() / 20.0;
                let mut changed = changes;
                match name {
                    "Speed" => changed.speed = value,
                    _ => changed.pitch = value,
                }
                // Changing it means planning the whole dance again.
                if changed != changes {
                    action = Some(Action::SetChanges(changed));
                }
            }
        }

        let mut corner = Vec2::new(column.x, column.y + 6.0);
        for (i, &option) in Mod::value_variants().iter().enumerate() {
            let (name, on) = (title(option), changes.mods.has(option));
            let mut drawn = chip(ui, &name, i, corner, column.x + column.width, on);
            if drawn.is_none() {
                corner = Vec2::new(column.x, corner.y + 36.0);
                drawn = chip(ui, &name, i, corner, f32::INFINITY, on);
            }
            let Some((width, response)) = drawn else {
                continue;
            };
            if response.hovered {
                self.tip = Some((help(option), corner.y + 15.0));
            }
            if response.clicked {
                let mut mods = changes.mods;
                mods.toggle(option);
                action = Some(Action::SetChanges(Changes { mods, ..changes }));
            }
            corner.x += width + 6.0;
        }
        column.y = corner.y + 32.0;
        action
    }

    fn view_look(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let mut action = None;
        column.y += 10.0;
        let place = column.take(TABS_HEIGHT);
        let (chosen, file) = match &self.saved.look {
            Look::Stock => (0, "File…".into()),
            Look::Current => (1, "File…".into()),
            Look::File(path) => (2, path.file_stem().unwrap_or_default().to_string_lossy()),
        };
        let names = ["Default", "My Rhythia", &*file];
        match segments(ui, "look", place, &names, Some(chosen)) {
            Some(0) if chosen != 0 => action = Some(Action::SetLook(Look::Stock)),
            Some(1) if chosen != 1 => action = Some(Action::SetLook(Look::Current)),
            // It can be chosen again, for a different file.
            Some(2) => action = Some(Action::Pick(Pick::Settings)),
            _ => {}
        }
        column.y += 4.0;
        if view_switch(ui, column, "Show HUD", self.saved.show_hud) {
            action = Some(Action::ToggleHud);
        }
        action
    }

    /// The player's scores and any opened replays. More than one makes a
    /// knockout. `height` is how much room there is for the whole panel.
    fn view_replays(&mut self, ui: &mut Ui, column: &mut Column, height: f32) -> Option<Action> {
        let mut action = None;
        column.y += 2.0;
        let rows = self.replay_rows();
        let is_knockout = self.is_knockout();
        if rows.is_empty() {
            column.y += 4.0;
            let lines = [
                "You have no replays on this map. Play it,",
                "or drop .rhr files on the window.",
            ];
            hint(ui, column, &lines);
            return None;
        }

        let step = REPLAY_HEIGHT + REPLAY_SPACING;
        let content_height = rows.len() as f32 * step - REPLAY_SPACING;
        // The rest of the panel should fit below it if that is possible.
        const REST: f32 = 575.0 + ROW_HEIGHT;
        let list_height = (height - REST)
            .max(MIN_REPLAYS * step - REPLAY_SPACING)
            .min(content_height);
        // There is space for a bar next to them.
        let place = column.take(list_height);
        let list = Rect::new(place.min.x, place.min.y, column.width + 10.0, list_height);
        let previous = ui.clip;
        ui.clip = list;
        self.replays_scroll.update(ui, list, content_height);
        let scroll = self.replays_scroll.position;
        let watched = self.selected.as_ref().map(|selected| &selected.watched[..]);
        let watched = watched.unwrap_or_default();
        for (i, row) in rows.into_iter().enumerate() {
            let top = place.min.y + i as f32 * step - scroll;
            let area = Rect::new(column.x, top, column.width, REPLAY_HEIGHT);
            if area.max.y < list.min.y || area.min.y > list.max.y {
                continue;
            }
            let player = watched.iter().position(|(id, _)| *id == row.id);
            let colour = player.map(|player| match watched.len() {
                1 => TEXT,
                players => player_colour(player, players).extend(1.0),
            });
            action = view_replay(ui, area, i, row, colour).or(action);
        }
        ui.clip = previous;

        if is_knockout {
            column.y += 4.0;
            if let Some(ranking) = view_ranking(ui, column, self.saved.ranking) {
                action = Some(Action::SetRanking(ranking));
            }
            let is_on = self.saved.rule == Rule::MaxCombo;
            if view_switch(ui, column, "Lose max combo and you're out", is_on) {
                let other = if is_on { Rule::Never } else { Rule::MaxCombo };
                action = Some(Action::SetRule(other));
            }
        } else {
            column.y += 8.0;
            let lines = [
                "Tick more than one box for a knockout,",
                "or drop .rhr files on the window.",
            ];
            hint(ui, column, &lines);
        }
        action
    }

    /// Those from files come first, and then the newest.
    fn replay_rows(&self) -> Vec<ReplayRow> {
        let Some(selected) = &self.selected else {
            return Vec::new();
        };
        let details = |misses: u32, speed: f32, mods: Mods, passed: bool| {
            let mut details = vec![format!("{misses} missed")];
            if speed != 1.0 {
                details.push(format!("{speed:.2}×"));
            }
            details.extend(mods.iter().map(title));
            if !passed {
                details.push("failed".to_owned());
            }
            details.join(", ")
        };
        let opened = selected.opened.iter().enumerate();
        let opened = opened.map(|(i, replay)| ReplayRow {
            id: Watching::Opened(i),
            accuracy: replay.accuracy.into(),
            from: replay.player.clone(),
            details: details(
                replay.misses,
                replay.speed,
                replay.mods,
                replay.failed_ms.is_none(),
            ),
        });
        let scores = selected.scores.iter().map(|score| ReplayRow {
            id: Watching::Score(score.id),
            accuracy: score.accuracy,
            from: score.played_at.clone(),
            details: details(score.misses, score.speed, score.mods, score.passed),
        });
        opened.chain(scores).collect()
    }

    /// A button that opens a menu.
    fn view_dropdown(
        &mut self,
        ui: &mut Ui,
        column: &mut Column,
        menu: Menu,
        name: &'static str,
        chosen: &str,
    ) {
        let button = control(ui, column, name, MUTED);
        let is_open = self.menu.is_some_and(|(open, _)| open == menu);
        let clicked = dropdown(ui, button, menu as usize, chosen, is_open);
        if clicked || is_open {
            self.menu = Some((menu, button));
        }
    }

    /// Below the button that opened it, if there is room.
    pub(super) fn view_menu(&mut self, ui: &mut Ui, window_height: f32) -> Option<Action> {
        let (menu, button) = self.menu?;
        let options = self.saved.dance;
        let choices = match menu {
            Menu::Style => choices(options.style, Action::Dance),
            Menu::Cursor => choices(options.cursor, |cursor| {
                Action::SetDance(Options { cursor, ..options })
            }),
        };
        let height = choices.len() as f32 * MENU_ROW_HEIGHT + 8.0;
        let shown = ui.ease_from(("menu", menu as usize), 0.0, 1.0);
        let top = (button.max.y + 6.0).min(window_height - height - 8.0);
        let top = top - 6.0 * (1.0 - shown);
        let area = Rect::new(button.min.x, top, button.size().x, height);
        ui.opacity = shown;
        ui.fill(area, 10.0, SEGMENT);
        ui.fill(area.shrink(1.0), 9.0, PANEL.lerp(SEGMENT, 0.5));
        let mut action = None;
        for (i, (name, help, chosen, choose)) in choices.into_iter().enumerate() {
            let top = area.min.y + 4.0 + i as f32 * MENU_ROW_HEIGHT;
            let row = Rect::new(area.min.x + 4.0, top, area.size().x - 8.0, MENU_ROW_HEIGHT);
            let response = ui.button(row);
            let is_lit = response.hovered || response.pressed;
            let light = ui.ease(("menu row", i), f32::from(is_lit));
            let least = if chosen { 0.1 } else { 0.0 };
            let colour = HOVER.with_w(least + (HOVER.w + 0.02) * light);
            ui.fill(row, 7.0, colour);
            let (x, y) = (row.min.x + 10.0, row.centre().y);
            ui.text(&name, x, y, Align::Left, row.size().x - 20.0, VALUE);
            if response.hovered {
                self.tip = Some((help, y));
            }
            if response.clicked {
                action = Some(choose);
            }
        }
        ui.opacity = 1.0;
        if ui.mouse.click.is_some() {
            self.menu = None;
        }
        action
    }

    /// Explains what is under the mouse, to the left of the panel.
    pub(super) fn view_tip(&self, ui: &mut Ui, right: f32) {
        let Some((text, y)) = &self.tip else {
            return;
        };
        let style = Style::new(12.5, Weight::Regular, TEXT);
        let width = ui.width(text, style) + 24.0;
        ui.opacity = ui.ease_from(("tip", 0), 0.0, 1.0);
        let area = Rect::new(right - width, y - 15.0, width, 30.0);
        ui.fill(area, 8.0, SEGMENT);
        let middle = area.centre();
        ui.text(text, middle.x, middle.y, Align::Centre, width, style);
        ui.opacity = 1.0;
    }
}

fn heading(ui: &mut Ui, column: &mut Column, text: &str) {
    let place = column.take(HEADING_HEIGHT);
    let (x, y, width) = (place.min.x, place.min.y, column.width);
    ui.fill(Rect::new(x, y + 20.0, width, 1.0), 0.0, BORDER);
    let style = Style::new(13.5, Weight::SemiBold, TEXT);
    ui.text(text, x, y + 45.0, Align::Left, width, style);
}

fn hint(ui: &mut Ui, column: &mut Column, lines: &[&str]) {
    for line in lines {
        let place = column.take(LINE_HEIGHT);
        let y = place.centre().y;
        ui.text(line, column.x, y, Align::Left, column.width, HINT);
    }
}

/// Names the next row, and returns the room there is for what it is about.
fn control(ui: &mut Ui, column: &mut Column, name: &str, colour: Vec4) -> Rect {
    let row = column.take(ROW_HEIGHT);
    let style = Style { colour, ..LABEL };
    let y = row.centre().y;
    ui.text(name, row.min.x, y, Align::Left, LABEL_WIDTH, style);
    let x = row.min.x + LABEL_WIDTH;
    Rect::new(x, y - 16.0, row.max.x - x, 32.0)
}

fn part_of(value: f32, range: std::ops::Range<f32>) -> f32 {
    (value - range.start) / (range.end - range.start)
}

/// Neither `part` nor `value` are there if it can't be used.
fn view_slider(
    ui: &mut Ui,
    column: &mut Column,
    name: &'static str,
    part: Option<f32>,
    value: Option<String>,
) -> Option<f32> {
    let colour = if part.is_some() { MUTED } else { FAINT };
    let area = control(ui, column, name, colour);
    let (y, width) = (area.centre().y, area.size().x - VALUE_WIDTH);
    let value = value.unwrap_or_default();
    ui.text(&value, area.max.x, y, Align::Right, VALUE_WIDTH, VALUE);
    slider(ui, name, area.min.x, y, width, part)
}

/// For how many cursors there are.
fn view_count(ui: &mut Ui, column: &mut Column, name: &'static str, count: usize) -> Option<usize> {
    let area = control(ui, column, name, MUTED);
    let names: Vec<_> = (1..=MAX_CURSORS).map(|count| count.to_string()).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let clicked = segments(ui, name, area, &names, Some(count - 1))?;
    (clicked + 1 != count).then_some(clicked + 1)
}

/// For what decides who is doing best in a knockout.
fn view_ranking(ui: &mut Ui, column: &mut Column, ranking: Ranking) -> Option<Ranking> {
    let area = control(ui, column, "Rank by", MUTED);
    let all = Ranking::value_variants();
    // There isn't room for the whole of every name.
    let names: Vec<_> = all
        .iter()
        .map(|option| match option {
            Ranking::Rp => "RP",
            Ranking::Accuracy => "Acc",
            Ranking::Score => "Score",
        })
        .collect();
    let chosen = all.iter().position(|&option| option == ranking);
    let clicked = all[segments(ui, "ranking", area, &names, chosen)?];
    (clicked != ranking).then_some(clicked)
}

/// Returns whether to turn it on or off.
fn view_switch(ui: &mut Ui, column: &mut Column, name: &'static str, on: bool) -> bool {
    let row = column.take(ROW_HEIGHT);
    let response = ui.button(row);
    let light = f32::from(response.hovered || response.pressed);
    let light = ui.ease((name, 1), light);
    let style = Style {
        colour: MUTED.lerp(TEXT, light),
        ..LABEL
    };
    let y = row.centre().y;
    let width = row.size().x - SWITCH_WIDTH - 8.0;
    ui.text(name, row.min.x, y, Align::Left, width, style);
    switch(ui, name, row.max.x - SWITCH_WIDTH, y, on);
    response.clicked
}

/// `colour` is that of its cursor if it is being watched.
fn view_replay(
    ui: &mut Ui,
    area: Rect,
    index: usize,
    row: ReplayRow,
    colour: Option<Vec4>,
) -> Option<Action> {
    let whole = ui.button(area);
    // The box adds it to the others, instead of only watching this one.
    let left = Rect::new(area.min.x, area.min.y, 38.0, area.size().y);
    let tick = ui.button(left);
    let light = ui.ease(("replay", index), f32::from(whole.hovered || whole.pressed));
    let on = ui.ease(("replay on", index), f32::from(colour.is_some()));
    ui.fill(area, 8.0, HOVER.with_w(HOVER.w * light * (1.0 - on)));
    ui.fill(area, 8.0, SEGMENT.with_w(on));

    let y = area.centre().y;
    let square = Rect::new(area.min.x + 11.0, y - 8.0, 16.0, 16.0);
    match colour {
        Some(colour) => ui.fill(square, 5.0, colour),
        None => {
            let is_lit = tick.hovered || tick.pressed;
            ui.outline(square, 5.0, if is_lit { TEXT } else { FAINT });
        }
    }
    let (left, right) = (area.min.x + 38.0, area.max.x - 11.0);
    let [upper, lower] = [y - 9.0, y + 10.0];
    let style = Style::new(13.5, Weight::Medium, TEXT);
    let accuracy = format!("{:.2}%", row.accuracy);
    ui.text(&accuracy, left, upper, Align::Left, 70.0, style);
    let width = right - left - 76.0;
    ui.text(&row.from, right, upper, Align::Right, width, SMALL);
    ui.text(&row.details, left, lower, Align::Left, right - left, SMALL);
    if tick.clicked {
        Some(Action::ToggleReplay(row.id))
    } else {
        whole.clicked.then_some(Action::Watch(row.id))
    }
}

/// What an option does.
fn help(option: impl ValueEnum) -> String {
    let value = option.to_possible_value();
    let help = value.and_then(|value| value.get_help().map(ToString::to_string));
    help.unwrap_or_default()
}

/// The name and help of each, whether it is chosen, and what choosing it does.
fn choices<T: ValueEnum + PartialEq>(
    chosen: T,
    choose: impl Fn(T) -> Action,
) -> Vec<(String, String, bool, Action)> {
    let all = T::value_variants().iter().map(|option| {
        let action = choose(option.clone());
        let is_chosen = *option == chosen;
        (
            title(option.clone()),
            help(option.clone()),
            is_chosen,
            action,
        )
    });
    all.collect()
}
