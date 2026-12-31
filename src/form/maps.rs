//! The list of maps to choose from.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table, TableState};

use super::{caret, difficulty_colour, typed};
use crate::changes::format_length;
use crate::library::{self, Entry};

/// Narrower terminals leave out who made the maps, and then the difficulty.
const WIDE: u16 = 90;
const MEDIUM: u16 = 60;

pub struct Maps {
    /// Those opened from files, newest first.
    opened: Vec<Entry>,
    library: Vec<Entry>,
    /// Sends the whole list each time that more is known, until it is done.
    loading: Option<Receiver<Vec<Entry>>>,
    query: String,
    /// The maps that match what is being searched for.
    found: Vec<Entry>,
    table: TableState,
    /// What stays selected when the list changes.
    selected: Option<PathBuf>,
    /// How many rows were shown last.
    rows: u16,
}

/// What the user did.
#[derive(Debug, PartialEq)]
pub enum Action {
    Select(Entry),
    /// Something that isn't in the list, but could be a file.
    Open(PathBuf),
    Quit,
}

impl Maps {
    /// Lists the game's maps and then those in a folder on another thread, as
    /// there could be a lot to read.
    pub fn load(opened: Vec<Entry>, folder: Option<PathBuf>, selected: Option<PathBuf>) -> Self {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let mut maps = library::game_maps();
            // These only fail if the form is closed.
            if sender.send(maps.clone()).is_ok()
                && let Some(folder) = folder
            {
                library::merge(&mut maps, library::maps_in(&folder));
                let _ = sender.send(maps);
            }
        });
        let mut maps = Self::new(opened, selected);
        maps.loading = Some(receiver);
        maps
    }

    fn new(opened: Vec<Entry>, selected: Option<PathBuf>) -> Self {
        let mut maps = Self {
            opened,
            library: Vec::new(),
            loading: None,
            query: String::new(),
            found: Vec::new(),
            table: TableState::default(),
            selected,
            rows: 1,
        };
        maps.search();
        maps
    }

    /// Adds any maps that have been listed since the last time.
    pub fn update(&mut self) {
        while let Some(loading) = &self.loading {
            match loading.try_recv() {
                Ok(library) => {
                    self.library = library;
                    self.search();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.loading = None,
            }
        }
    }

    pub fn add_opened(&mut self, entry: Entry) {
        self.selected = Some(entry.path.clone());
        self.opened.retain(|other| other.path != entry.path);
        self.opened.insert(0, entry);
        self.query.clear();
        self.search();
    }

    /// Has to be called when the maps or what is being searched for changes.
    fn search(&mut self) {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let all = self.opened.iter().chain(&self.library);
        let found = all.filter(|entry| entry.matches(&words));
        self.found = found.cloned().collect();
        let is_selected = |entry: &Entry| Some(&entry.path) == self.selected.as_ref();
        // The best guess for a search is the first, wherever the selection was.
        let selected = if words.is_empty() {
            self.found.iter().position(is_selected).unwrap_or(0)
        } else {
            0
        };
        self.table
            .select((!self.found.is_empty()).then_some(selected));
    }

    /// Moves the selection, stopping at the ends.
    fn go(&mut self, by: isize) {
        let Some(last) = self.found.len().checked_sub(1) else {
            return;
        };
        let selected = self.table.selected().unwrap_or(0);
        let selected = selected.saturating_add_signed(by).min(last);
        self.table.select(Some(selected));
        self.selected = Some(self.found[selected].path.clone());
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let page = isize::try_from(self.rows).unwrap_or(1).max(1);
        match key.code {
            KeyCode::Up => self.go(-1),
            KeyCode::Down => self.go(1),
            KeyCode::PageUp => self.go(-page),
            KeyCode::PageDown => self.go(page),
            KeyCode::Home => self.go(isize::MIN),
            KeyCode::End => self.go(isize::MAX),
            KeyCode::Enter => {
                let selected = self.table.selected().and_then(|i| self.found.get(i));
                if let Some(entry) = selected {
                    let entry = entry.clone();
                    self.selected = Some(entry.path.clone());
                    return Some(Action::Select(entry));
                }
                // Dropping a file on a terminal types where it is.
                let path = Path::new(self.query.trim().trim_matches('"'));
                return path.is_file().then(|| Action::Open(path.to_owned()));
            }
            KeyCode::Esc if self.query.is_empty() => return Some(Action::Quit),
            KeyCode::Esc => {
                self.query.clear();
                self.search();
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.search();
            }
            _ => {
                if let Some(letter) = typed(key) {
                    self.query.push(letter);
                    self.search();
                }
            }
        }
        None
    }

    pub fn hints(&self) -> &'static str {
        if self.query.is_empty() {
            "Type to search   ↑↓ move   Enter select   Esc quit"
        } else {
            "↑↓ move   Enter select   Esc clear the search"
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let [top, _, list] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(area);

        let total = self.opened.len() + self.library.len();
        let count = match (self.loading.is_some(), self.query.is_empty()) {
            (true, _) => "Loading maps…".to_owned(),
            (_, true) => format!("{total} maps"),
            (_, false) => format!("{} of {total} maps", self.found.len()),
        };
        let count = Line::from(count).dim().right_aligned();
        let width = count.width() as u16 + 2;
        let [search, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(top);
        frame.render_widget(count, right);
        let mut line = vec![Span::raw("  Search  ").dim()];
        line.extend(caret(&self.query, search.width.saturating_sub(12).into()));
        frame.render_widget(Line::from(line), search);

        self.rows = list.height;
        if self.found.is_empty() {
            let text = if self.loading.is_some() {
                ""
            } else if total == 0 {
                "  No maps were found. Download some in Rhythia, or drop a .sspm file here"
            } else {
                "  No maps match"
            };
            frame.render_widget(Line::from(text).dim(), list);
            return;
        }
        let selected = self.table.selected();
        let rows = self.found.iter().enumerate().map(|(i, entry)| {
            let is_selected = Some(i) == selected;
            let quiet = if is_selected {
                Style::new()
            } else {
                Style::new().dim()
            };
            let stars = entry
                .star_rating
                .map_or(String::new(), |stars| format!("{stars:.2} ★"));
            let mut cells = vec![Cell::from(&*entry.title)];
            if list.width >= WIDE {
                cells.push(Cell::from(&*entry.mappers).style(quiet));
            }
            if list.width >= MEDIUM {
                let colour = difficulty_colour(entry.difficulty);
                cells.push(Cell::from(&*entry.difficulty_name).style(colour));
            }
            cells.push(Cell::from(Line::from(stars).right_aligned()));
            let length = Line::from(format_length(entry.length_ms)).right_aligned();
            cells.push(Cell::from(length).style(quiet));
            Row::new(cells)
        });
        let mut widths = vec![Constraint::Fill(3)];
        if list.width >= WIDE {
            widths.push(Constraint::Fill(1));
        }
        if list.width >= MEDIUM {
            widths.push(Constraint::Length(20));
        }
        widths.extend([Constraint::Length(7), Constraint::Length(6)]);
        let table = Table::new(rows, widths)
            .column_spacing(2)
            .highlight_symbol("› ")
            .row_highlight_style(Style::new().bold());
        frame.render_stateful_widget(table, list, &mut self.table);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str) -> Entry {
        Entry {
            path: title.into(),
            title: title.to_owned(),
            mappers: "someone".to_owned(),
            difficulty: 3,
            difficulty_name: "Hard".to_owned(),
            star_rating: Some(4.5),
            length_ms: 5000,
        }
    }

    fn maps() -> Maps {
        let titles = ["apple", "banana", "cherry", "blackberry"];
        Maps::new(titles.map(entry).to_vec(), Some("cherry".into()))
    }

    fn press(maps: &mut Maps, code: KeyCode) -> Option<Action> {
        maps.key(code.into())
    }

    fn selected(maps: &mut Maps) -> String {
        match press(maps, KeyCode::Enter) {
            Some(Action::Select(entry)) => entry.title,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn starts_at_the_last_map() {
        assert_eq!(selected(&mut maps()), "cherry");
    }

    #[test]
    fn moving_stops_at_the_ends() {
        let mut maps = maps();
        for (key, expected) in [
            (KeyCode::Down, "blackberry"),
            (KeyCode::Down, "blackberry"),
            (KeyCode::Home, "apple"),
            (KeyCode::Up, "apple"),
            (KeyCode::End, "blackberry"),
        ] {
            press(&mut maps, key);
            assert_eq!(selected(&mut maps), expected);
        }
    }

    #[test]
    fn searching_selects_the_first() {
        let mut maps = maps();
        for letter in "b".chars() {
            press(&mut maps, KeyCode::Char(letter));
        }
        assert_eq!(selected(&mut maps), "banana");
        press(&mut maps, KeyCode::Char('z'));
        assert_eq!(press(&mut maps, KeyCode::Enter), None);
        // Going back shows where it was in the whole list.
        assert_eq!(press(&mut maps, KeyCode::Esc), None);
        assert_eq!(selected(&mut maps), "banana");
        assert_eq!(press(&mut maps, KeyCode::Esc), Some(Action::Quit));
    }
}
