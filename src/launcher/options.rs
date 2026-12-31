//! The options below the preview, for how the selected map is shown.

use std::time::SystemTime;

use clap::ValueEnum;
use glam::{Vec2, Vec4};

use super::saved::{LENGTHS, SIZES};
use super::view::{MARGIN, title};
use super::widgets::{
    BOX_SIZE, LABEL, RADIUS, SMALL, VALUE, checkbox, choices, dropdown, option, slider, value_at,
};
use super::{Action, Launcher, Look, Menu, Pick, Watching};
use crate::changes::{Changes, Mod, Mods, SPEEDS};
use crate::dance::{Cursor, MAX_CURSORS, Options};
use crate::judge::points;
use crate::knockout::{Ranking, Rule};
use crate::render::{player_colour, with_commas};
use crate::ui::theme::{FAINT, FIELD, HOVER, MUTED, RAISED, TEXT, TRACK};
use crate::ui::{Align, Rect, Style, Ui};

/// Above and below all of the options.
const PADDING: f32 = 8.0;
const ROW_HEIGHT: f32 = 34.0;
const LABEL_WIDTH: f32 = 74.0;
const VALUE_WIDTH: f32 = 60.0;
/// There are two columns if they are at least this wide.
const LEAST_WIDTH: f32 = 300.0;
const MOST_WIDTH: f32 = 420.0;
const GAP: f32 = 36.0;

const MOD_HEIGHT: f32 = 26.0;
/// Those that can't be used at the same time are next to each other.
const MODS: [Mod; 6] = [
    Mod::Mirror,
    Mod::DoubleMirror,
    Mod::Ghost,
    Mod::HalfGhost,
    Mod::HardRock,
    Mod::Chaos,
];

const REPLAY_HEIGHT: f32 = 29.0;
/// How many can be seen at once if the other options are below them.
const REPLAYS_ABOVE: f32 = 5.0;
/// Where columns are, from the left and right of a replay.
const NAME_LEFT: f32 = BOX_SIZE + 9.0;
const DETAILS_LEFT: f32 = 114.0;
const ACCURACY_RIGHT: f32 = 58.0;
const ACCURACY_WIDTH: f32 = 56.0;

const HINT_HEIGHT: f32 = 18.0;
const MENU_ROW_HEIGHT: f32 = 30.0;
/// The most room that is needed next to a menu to explain what is in it.
const TIP_WIDTH: f32 = 340.0;

const SECONDS_IN_YEAR: u64 = 31_556_952;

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

/// Explains something.
pub(super) struct Tip {
    text: String,
    /// The middle of one of its ends, and which one that is.
    position: Vec2,
    align: Align,
}

/// The player's score on the selected map, or a replay from a file.
struct ReplayRow {
    id: Watching,
    accuracy: f64,
    /// `None` for maps without a rating.
    points: Option<u64>,
    /// Who played it or when.
    from: String,
    details: String,
}

impl Launcher {
    pub(super) fn view_options(&mut self, ui: &mut Ui, area: Rect) -> Option<Action> {
        ui.clip = area;
        let room = area.size().x - 2.0 * MARGIN;
        let half = (room - GAP) / 2.0;
        let has_two = half >= LEAST_WIDTH;
        let width = if has_two { half.min(MOST_WIDTH) } else { room };
        let left = area.min.x + MARGIN;
        let scroll = self.options_scroll.position;
        let top = area.min.y + PADDING;
        let mut first = Column {
            x: left,
            y: top - scroll,
            width,
        };
        let mut second = has_two.then_some(Column {
            x: left + width + GAP,
            ..first
        });

        let mut action = None;
        let mut scrolled = area;
        let mut bottom = f32::NEG_INFINITY;
        if self.shows_replays {
            if let Some(second) = &second {
                // The replays stay where they are, as they have their own bar.
                first.y = top;
                scrolled.min.x = second.x - MARGIN / 2.0;
            }
            let height = match has_two {
                true => area.size().y - 2.0 * PADDING,
                false => f32::INFINITY,
            };
            action = self.view_replays(ui, &mut first, height);
            if !has_two {
                first.y += PADDING;
            }
        } else {
            action = self.view_dance(ui, &mut first).or(action);
            bottom = first.y;
        }
        let column = second.as_mut().unwrap_or(&mut first);
        action = if self.shows_replays {
            self.view_watching(ui, column).or(action)
        } else {
            self.view_changes(ui, column).or(action)
        };
        bottom = bottom.max(column.y);
        let content_height = bottom + scroll - area.min.y + PADDING;
        self.options_scroll.update(ui, scrolled, content_height);
        ui.clip = Rect::EVERYWHERE;
        action
    }

    /// How to dance.
    fn view_dance(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let options = self.saved.dance;
        let style = title(options.style);
        self.view_dropdown(ui, column, Menu::Style, "Dance", &style);
        self.view_cursor_type(ui, column);
        let mut action = self.view_cursor(ui, column);
        if let Some(tag) = view_count(ui, column, "Tag", options.tag) {
            action = Some(Action::SetDance(Options { tag, ..options }));
        }
        self.view_mirror(ui, column).or(action)
    }

    /// How to show replays.
    fn view_watching(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let mut action = None;
        if self.is_knockout() {
            if let Some(ranking) = view_ranking(ui, column, self.saved.ranking) {
                action = Some(Action::SetRanking(ranking));
            }
            let is_on = self.saved.rule == Rule::MaxCombo;
            let row = column.take(ROW_HEIGHT);
            if option(ui, "Lose max combo and you're out", 100, row, is_on).clicked {
                let other = if is_on { Rule::Never } else { Rule::MaxCombo };
                action = Some(Action::SetRule(other));
            }
        }
        action = self.view_cursor(ui, column).or(action);
        action = self.view_look(ui, column).or(action);
        self.view_cursor_type(ui, column);
        self.view_mirror(ui, column).or(action)
    }

    /// Everyone in a knockout has their own colour.
    fn cursor(&self) -> Cursor {
        match self.saved.dance.cursor {
            Cursor::Rhythia => Cursor::Rhythia,
            _ if self.is_knockout() => Cursor::Solid,
            cursor => cursor,
        }
    }

    fn view_cursor_type(&mut self, ui: &mut Ui, column: &mut Column) {
        let cursor = title(self.cursor());
        self.view_dropdown(ui, column, Menu::Cursor, "Cursor", &cursor);
    }

    fn view_mirror(&self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let options = self.saved.dance;
        let mirror = view_count(ui, column, "Mirror", options.mirror)?;
        Some(Action::SetDance(Options { mirror, ..options }))
    }

    /// How big the cursor and its trail are.
    fn view_cursor(&self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let mut action = None;
        let options = self.saved.dance;
        // The game's own settings decide these for its cursor.
        let enabled = options.cursor != Cursor::Rhythia;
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
        action
    }

    /// How the song is changed, and what it all looks like.
    fn view_changes(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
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

        let rows = MODS.len().div_ceil(2) as f32;
        let area = control(ui, column, "Mods", MUTED);
        // These are closer together than other rows.
        column.y += (rows - 1.0) * MOD_HEIGHT;
        let width = area.size().x / 2.0;
        let first = area.centre().y - MOD_HEIGHT / 2.0;
        for (i, &choice) in MODS.iter().enumerate() {
            let x = area.min.x + (i % 2) as f32 * width;
            let y = first + (i / 2) as f32 * MOD_HEIGHT;
            let place = Rect::new(x, y, width, MOD_HEIGHT);
            let response = option(ui, &title(choice), i, place, changes.mods.has(choice));
            if response.hovered {
                self.tip = Some(Tip {
                    text: help(choice),
                    position: Vec2::new(x, y - 14.0),
                    align: Align::Left,
                });
            }
            if response.clicked {
                let mut mods = changes.mods;
                mods.toggle(choice);
                action = Some(Action::SetChanges(Changes { mods, ..changes }));
            }
        }
        self.view_look(ui, column).or(action)
    }

    fn view_look(&mut self, ui: &mut Ui, column: &mut Column) -> Option<Action> {
        let chosen = match &self.saved.look {
            Look::Stock => "Default".into(),
            Look::Current => "My Rhythia".into(),
            Look::File(path) => path.file_stem().unwrap_or_default().to_string_lossy(),
        };
        let chosen = chosen.into_owned();
        self.view_dropdown(ui, column, Menu::Look, "Look", &chosen);
        let row = column.take(ROW_HEIGHT);
        let response = option(ui, "Show HUD", 101, row, self.saved.show_hud);
        response.clicked.then_some(Action::ToggleHud)
    }

    /// The player's scores and any opened replays. More than one makes a
    /// knockout. `height` is how much room there is for them.
    fn view_replays(&mut self, ui: &mut Ui, column: &mut Column, height: f32) -> Option<Action> {
        let rows = self.replay_rows();
        if rows.is_empty() {
            column.y += 6.0;
            let lines = [
                "You have no replays on this map. Play it,",
                "or drop .rhr files on the window.",
            ];
            hint(ui, column, &lines);
            return None;
        }

        let mut action = None;
        let lines = [
            "Tick more than one for a knockout,",
            "or drop .rhr files on the window.",
        ];
        let lines: &[&str] = if self.is_knockout() { &[] } else { &lines };
        let hint_height = match lines.len() {
            0 => 0.0,
            count => count as f32 * HINT_HEIGHT + 6.0,
        };
        let content_height = rows.len() as f32 * REPLAY_HEIGHT;
        let most = match height.is_finite() {
            true => (height - hint_height).max(REPLAY_HEIGHT),
            false => REPLAYS_ABOVE * REPLAY_HEIGHT,
        };
        // There is space for a bar next to them.
        let place = column.take(most.min(content_height));
        let list = Rect {
            min: Vec2::new(place.min.x - MARGIN / 2.0, place.min.y),
            max: place.max + Vec2::new(MARGIN, 0.0),
        };
        // They use some of the space between the columns, if there are two.
        let width = column.width + if height.is_finite() { 8.0 } else { 0.0 };
        let previous = ui.clip;
        ui.clip = list.overlap(previous);
        self.replays_scroll.update(ui, list, content_height);
        let scroll = self.replays_scroll.position;
        let watched = self.selected.as_ref().map(|selected| &selected.watched[..]);
        let watched = watched.unwrap_or_default();
        for (i, row) in rows.into_iter().enumerate() {
            let top = place.min.y + i as f32 * REPLAY_HEIGHT - scroll;
            let area = Rect::new(column.x, top, width, REPLAY_HEIGHT);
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
        if !lines.is_empty() {
            column.y += 6.0;
            hint(ui, column, lines);
        }
        action
    }

    /// Those from files come first, and then the newest.
    fn replay_rows(&self) -> Vec<ReplayRow> {
        let Some(selected) = &self.selected else {
            return Vec::new();
        };
        let details = |passed: bool, misses: u32, speed: f32, mods: Mods| {
            // This comes first, as there might not be room for all of them.
            let mut details = Vec::new();
            if !passed {
                details.push("Failed".to_owned());
            }
            details.push(format!("{misses} missed"));
            if speed != 1.0 {
                details.push(format!("{speed:.2}×"));
            }
            details.extend(mods.iter().map(title));
            details.join(", ")
        };
        let stars = selected.map.star_rating;
        let points = |accuracy: f64, speed: f32| {
            (stars > 0.0).then(|| points(stars * f64::from(speed), accuracy / 100.0))
        };
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let year = 1970 + now.map_or(0, |now| now.as_secs() / SECONDS_IN_YEAR);
        let opened = selected.opened.iter().enumerate();
        let opened = opened.map(|(i, replay)| ReplayRow {
            id: Watching::Opened(i),
            accuracy: replay.accuracy.into(),
            points: points(replay.accuracy.into(), replay.speed),
            from: replay.player.clone(),
            details: details(
                replay.failed_ms.is_none(),
                replay.misses,
                replay.speed,
                replay.mods,
            ),
        });
        let scores = selected.scores.iter().map(|score| ReplayRow {
            id: Watching::Score(score.id),
            accuracy: score.accuracy,
            points: points(score.accuracy, score.speed),
            from: short_date(&score.played_at, year),
            details: details(score.passed, score.misses, score.speed, score.mods),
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

    /// Below the button that opened it if there is room, or else above it.
    pub(super) fn view_menu(&mut self, ui: &mut Ui, window: Vec2) -> Option<Action> {
        let (menu, button) = self.menu?;
        let options = self.saved.dance;
        let choices = match menu {
            Menu::Style => all_choices(options.style, Action::Dance),
            Menu::Cursor => all_choices(self.cursor(), |cursor| {
                Action::SetDance(Options { cursor, ..options })
            }),
            Menu::Look => look_choices(&self.saved.look),
        };
        let height = choices.len() as f32 * MENU_ROW_HEIGHT + 2.0;
        let below = button.max.y + 4.0;
        let top = if below + height + 8.0 <= window.y {
            below
        } else {
            (button.min.y - 4.0 - height).max(8.0)
        };
        let area = Rect::new(button.min.x, top, button.size().x, height);
        ui.opacity = ui.ease_from(("menu", menu as usize), 0.0, 1.0);
        ui.fill(area, RADIUS, FIELD);
        let is_left = area.max.x + 8.0 + TIP_WIDTH <= window.x;
        let mut action = None;
        for (i, (name, help, chosen, choose)) in choices.into_iter().enumerate() {
            let top = area.min.y + 1.0 + i as f32 * MENU_ROW_HEIGHT;
            let row = Rect::new(area.min.x + 1.0, top, area.size().x - 2.0, MENU_ROW_HEIGHT);
            let response = ui.button(row);
            let is_lit = response.hovered || response.pressed;
            let light = ui.ease(("menu row", i), f32::from(is_lit));
            if chosen {
                ui.fill(row, RADIUS - 1.0, RAISED);
            }
            ui.fill(row, RADIUS - 1.0, HOVER.with_w(1.5 * HOVER.w * light));
            let (x, y) = (row.min.x + 9.0, row.centre().y);
            ui.text(&name, x, y, Align::Left, row.size().x - 18.0, VALUE);
            if response.hovered {
                let (x, align) = match is_left {
                    true => (area.max.x + 8.0, Align::Left),
                    false => (area.min.x - 8.0, Align::Right),
                };
                self.tip = Some(Tip {
                    text: help,
                    position: Vec2::new(x, y),
                    align,
                });
            }
            if response.clicked {
                action = Some(choose);
            }
        }
        ui.outline(area, RADIUS, TRACK);
        ui.opacity = 1.0;
        if ui.mouse.click.is_some() {
            self.menu = None;
        }
        action
    }

    /// Explains what is under the mouse.
    pub(super) fn view_tip(&self, ui: &mut Ui, window: Vec2) {
        let Some(tip) = &self.tip else {
            return;
        };
        let style = Style::new(13.0, TEXT);
        let width = ui.width(&tip.text, style) + 20.0;
        let left = match tip.align {
            Align::Left => tip.position.x,
            Align::Centre => tip.position.x - width / 2.0,
            Align::Right => tip.position.x - width,
        };
        let left = left.min(window.x - width - 8.0).max(8.0);
        ui.opacity = ui.ease_from(("tip", 0), 0.0, 1.0);
        let area = Rect::new(left, tip.position.y - 14.0, width, 28.0);
        ui.fill(area, RADIUS, TRACK);
        let middle = area.centre();
        ui.text(&tip.text, middle.x, middle.y, Align::Centre, width, style);
        ui.opacity = 1.0;
    }
}

fn hint(ui: &mut Ui, column: &mut Column, lines: &[&str]) {
    for line in lines {
        let place = column.take(HINT_HEIGHT);
        let y = place.centre().y;
        ui.text(line, column.x, y, Align::Left, column.width, SMALL);
    }
}

/// Names the next row, and returns the room there is for what it is about.
fn control(ui: &mut Ui, column: &mut Column, name: &str, colour: Vec4) -> Rect {
    let row = column.take(ROW_HEIGHT);
    let style = Style { colour, ..LABEL };
    let y = row.centre().y;
    ui.text(name, row.min.x, y, Align::Left, LABEL_WIDTH - 4.0, style);
    let x = row.min.x + LABEL_WIDTH;
    Rect::new(x, y - 14.0, row.max.x - x, 28.0)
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
    let width = (area.size().x / MAX_CURSORS as f32).min(32.0);
    let place = |i: usize| Rect::new(area.min.x + i as f32 * width, area.min.y, width, 28.0);
    let names: Vec<_> = (1..=MAX_CURSORS).map(|count| count.to_string()).collect();
    let all = names.iter().enumerate();
    let all = all.map(|(i, name)| (place(i), name.as_str()));
    let clicked = choices(ui, name, all, Some(count - 1))?;
    (clicked + 1 != count).then_some(clicked + 1)
}

/// For what decides who is doing best in a knockout.
fn view_ranking(ui: &mut Ui, column: &mut Column, ranking: Ranking) -> Option<Ranking> {
    let area = control(ui, column, "Rank by", MUTED);
    let all = Ranking::value_variants();
    let mut x = area.min.x;
    let names = all.iter().map(|option| match option {
        Ranking::Rp => "RP",
        Ranking::Accuracy => "Accuracy",
        Ranking::Score => "Score",
    });
    let places: Vec<_> = names
        .map(|name| {
            let place = Rect::new(x, area.min.y, ui.width(name, LABEL) + 20.0, 28.0);
            x = place.max.x;
            (place, name)
        })
        .collect();
    let chosen = all.iter().position(|&option| option == ranking);
    let clicked = all[choices(ui, "ranking", places, chosen)?];
    (clicked != ranking).then_some(clicked)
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
    let left = Rect {
        min: area.min - Vec2::new(MARGIN / 2.0, 0.0),
        max: Vec2::new(area.min.x + NAME_LEFT, area.max.y),
    };
    let tick = ui.button(left);
    let is_lit = whole.hovered || whole.pressed;
    let light = ui.ease(("replay", index), f32::from(is_lit));
    let is_lit = tick.hovered || tick.pressed;
    let box_light = ui.ease(("replay box", index), f32::from(is_lit));
    checkbox(ui, area, BOX_SIZE, colour, box_light);

    let on = if colour.is_some() { 1.0 } else { light };
    let style = Style {
        colour: MUTED.lerp(TEXT, on),
        ..VALUE
    };
    let y = area.centre().y;
    let (left, right) = (area.min.x, area.max.x);
    let width = DETAILS_LEFT - NAME_LEFT - 8.0;
    ui.text(&row.from, left + NAME_LEFT, y, Align::Left, width, style);
    let accuracy = format!("{:.2}%", row.accuracy);
    let accuracy_right = right - ACCURACY_RIGHT;
    ui.text(&accuracy, accuracy_right, y, Align::Right, 70.0, style);
    if let Some(points) = row.points {
        let points = format!("{} RP", with_commas(points));
        ui.text(&points, right, y, Align::Right, ACCURACY_RIGHT - 6.0, SMALL);
    }
    let left = left + DETAILS_LEFT;
    let width = accuracy_right - ACCURACY_WIDTH - 6.0 - left;
    ui.text(&row.details, left, y, Align::Left, width, SMALL);
    if tick.clicked {
        Some(Action::ToggleReplay(row.id))
    } else {
        whole.clicked.then_some(Action::Watch(row.id))
    }
}

/// When something was, such as "23 Oct 19:22" for "2026-10-23 19:22". If it
/// wasn't this year then that is there instead of the time.
fn short_date(date: &str, this_year: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let short = || {
        let (day, time) = date.split_once(' ')?;
        let mut parts = day.split('-').map(|part| part.parse::<u64>().ok());
        let [year, month, day] = [parts.next()??, parts.next()??, parts.next()??];
        let month = MONTHS.get((month as usize).checked_sub(1)?)?;
        Some(match year == this_year {
            true => format!("{day} {month} {time}"),
            false => format!("{day} {month} {year}"),
        })
    };
    short().unwrap_or_else(|| date.to_owned())
}

/// What an option does.
fn help(option: impl ValueEnum) -> String {
    let value = option.to_possible_value();
    let help = value.and_then(|value| value.get_help().map(ToString::to_string));
    help.unwrap_or_default()
}

/// The name and help of each, whether it is chosen, and what choosing it does.
fn all_choices<T: ValueEnum + PartialEq>(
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

/// The same for where the look comes from.
fn look_choices(look: &Look) -> Vec<(String, String, bool, Action)> {
    let choice = |name: &str, help: &str, is_chosen, action| {
        (name.to_owned(), help.to_owned(), is_chosen, action)
    };
    vec![
        choice(
            "Default",
            "What Rhythia looks like at first",
            *look == Look::Stock,
            Action::SetLook(Look::Stock),
        ),
        choice(
            "My Rhythia",
            "What you have selected in Rhythia",
            *look == Look::Current,
            Action::SetLook(Look::Current),
        ),
        // It can be chosen again, for a different file.
        choice(
            "File…",
            "A Rhythia skin or settings",
            matches!(look, Look::File(_)),
            Action::Pick(Pick::Settings),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_short() {
        assert_eq!(short_date("2026-10-03 19:22", 2026), "3 Oct 19:22");
        assert_eq!(short_date("2025-12-31 09:05", 2026), "31 Dec 2025");
        for unknown in ["", "yesterday", "2026-13-01 10:00"] {
            assert_eq!(short_date(unknown, 2026), unknown);
        }
    }

    #[test]
    fn every_mod_is_shown() {
        assert!(
            Mod::value_variants()
                .iter()
                .all(|option| MODS.contains(option))
        );
    }
}
