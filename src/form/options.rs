//! How to play the map that was chosen. Every option is on one page, so that
//! changing one doesn't mean going through the rest.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::values::{Field, Kind, LOOK_FILE, Values};
use super::{caret, typed};

/// Where values start.
const LABEL_WIDTH: usize = 14;
/// Where the explanations start, unless a value is longer than that.
const HELP_COLUMN: usize = 38;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Focus {
    Field(Field),
    /// Watching or starting to record.
    First,
    /// Choosing how to record, or not doing so after all.
    Second,
}

/// Something that is open for the field that has focus.
#[derive(Debug, PartialEq)]
enum Open {
    /// Which one is about to be chosen.
    List(usize),
    Text(String),
}

/// What the user did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Back,
    Watch,
    Record,
}

pub struct Page {
    focus: Focus,
    open: Option<Open>,
    /// Whether the options for recording are shown.
    is_video: bool,
    /// How many lines are above what is shown.
    scroll: usize,
}

impl Default for Page {
    /// Watching a map again only takes pressing Enter.
    fn default() -> Self {
        Self {
            focus: Focus::First,
            open: None,
            is_video: false,
            scroll: 0,
        }
    }
}

impl Page {
    /// `length_ms` is how long the map is.
    pub fn key(
        &mut self,
        key: KeyEvent,
        values: &mut Values,
        default_name: &str,
        length_ms: u32,
    ) -> Result<Option<Action>, String> {
        match (self.focus, &self.open) {
            (Focus::Field(field), Some(Open::List(i))) => {
                self.list_key(key, field, *i, values, default_name)?;
            }
            (Focus::Field(field), Some(Open::Text(_))) => {
                self.text_key(key, field, values, length_ms)?;
            }
            _ => return self.page_key(key, values, default_name, length_ms),
        }
        Ok(None)
    }

    fn page_key(
        &mut self,
        key: KeyEvent,
        values: &mut Values,
        default_name: &str,
        length_ms: u32,
    ) -> Result<Option<Action>, String> {
        match (key.code, self.focus) {
            (KeyCode::Up | KeyCode::BackTab, _) => self.go(values, false),
            (KeyCode::Down | KeyCode::Tab, _) => self.go(values, true),
            (KeyCode::Esc, _) => {
                if !self.is_video {
                    return Ok(Some(Action::Back));
                }
                self.hide_video();
            }
            (KeyCode::Left | KeyCode::Right, Focus::First) => self.focus = Focus::Second,
            (KeyCode::Left | KeyCode::Right, Focus::Second) => self.focus = Focus::First,
            (KeyCode::Left | KeyCode::Right, Focus::Field(field)) => {
                if matches!(field, Field::Look | Field::Mods | Field::Output) {
                    self.open(field, values, default_name);
                } else {
                    field.step(values, key.code == KeyCode::Right, length_ms);
                }
            }
            (KeyCode::Enter | KeyCode::Char(' '), Focus::First) => {
                return Ok(Some(if self.is_video {
                    Action::Record
                } else {
                    Action::Watch
                }));
            }
            (KeyCode::Enter | KeyCode::Char(' '), Focus::Second) => {
                if self.is_video {
                    self.hide_video();
                } else {
                    self.is_video = true;
                    self.focus = Focus::First;
                }
            }
            (KeyCode::Enter | KeyCode::Char(' '), Focus::Field(field)) => {
                if field.kind() == Kind::Switch {
                    field.step(values, true, length_ms);
                } else {
                    self.open(field, values, default_name);
                }
            }
            (KeyCode::Backspace | KeyCode::Delete, Focus::Field(field)) => field.reset(values),
            (_, Focus::Field(field)) if matches!(field.kind(), Kind::Number | Kind::Text) => {
                // Typing replaces what was there.
                if let Some(letter) = typed(key) {
                    self.open = Some(Open::Text(letter.to_string()));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn open(&mut self, field: Field, values: &Values, default_name: &str) {
        self.open = Some(match field.kind() {
            Kind::List | Kind::Several => {
                let choices = field.choices(values);
                let chosen = choices.iter().position(|choice| choice.chosen);
                Open::List(chosen.unwrap_or(0))
            }
            _ => Open::Text(field.text(values, default_name)),
        });
    }

    fn list_key(
        &mut self,
        key: KeyEvent,
        field: Field,
        i: usize,
        values: &mut Values,
        default_name: &str,
    ) -> Result<(), String> {
        let count = field.choices(values).len();
        let is_several = field.kind() == Kind::Several;
        match key.code {
            KeyCode::Up => self.open = Some(Open::List((i + count - 1) % count)),
            KeyCode::Down => self.open = Some(Open::List((i + 1) % count)),
            KeyCode::Home => self.open = Some(Open::List(0)),
            KeyCode::End => self.open = Some(Open::List(count - 1)),
            KeyCode::Enter | KeyCode::Char(' ') if field == Field::Look && i == LOOK_FILE => {
                self.open = Some(Open::Text(field.text(values, default_name)));
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                field.choose(values, i)?;
                if !is_several {
                    self.open = None;
                }
            }
            KeyCode::Esc | KeyCode::Left => self.open = None,
            KeyCode::Tab | KeyCode::BackTab => {
                self.open = None;
                self.go(values, key.code == KeyCode::Tab);
            }
            _ => {}
        }
        Ok(())
    }

    fn text_key(
        &mut self,
        key: KeyEvent,
        field: Field,
        values: &mut Values,
        length_ms: u32,
    ) -> Result<(), String> {
        let Some(Open::Text(text)) = &mut self.open else {
            return Ok(());
        };
        match key.code {
            KeyCode::Esc => self.open = None,
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Enter | KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {
                let entered = field.enter(values, text, length_ms);
                entered.map_err(|error| format!("{}: {error}", field.name()))?;
                self.open = None;
                match key.code {
                    KeyCode::Up | KeyCode::BackTab => self.go(values, false),
                    KeyCode::Down | KeyCode::Tab => self.go(values, true),
                    _ => {}
                }
            }
            _ => text.extend(typed(key)),
        }
        Ok(())
    }

    fn hide_video(&mut self) {
        self.is_video = false;
        self.focus = Focus::Second;
    }

    /// Goes to the next or previous field. The buttons are after the last, and
    /// before the first.
    fn go(&mut self, values: &Values, down: bool) {
        let fields = Field::all(values, self.is_video);
        let place = match self.focus {
            Focus::Field(field) => fields.iter().position(|&other| other == field),
            _ => None,
        };
        let next = match (place, down) {
            (Some(i), true) => fields.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| fields.get(i)),
            (None, true) => fields.first(),
            (None, false) => fields.last(),
        };
        self.focus = next.map_or(Focus::First, |&field| Focus::Field(field));
    }

    pub fn is_video(&self) -> bool {
        self.is_video
    }

    pub fn hints(&self) -> &'static str {
        match (self.focus, &self.open) {
            (Focus::Field(Field::Mods), Some(Open::List(_))) => {
                "↑↓ move   Enter turn on or off   Esc done"
            }
            (_, Some(Open::List(_))) => "↑↓ move   Enter choose   Esc cancel",
            (Focus::Field(Field::Look), Some(Open::Text(_))) => {
                "Type a path or drop the file here   Enter done   Esc cancel"
            }
            (_, Some(Open::Text(_))) => "Enter done   Esc cancel",
            (Focus::Field(field), None) => match field.kind() {
                Kind::Number => "↑↓ move   ←→ change   or type a value   Del reset   Esc back",
                Kind::List => "↑↓ move   Enter open   ←→ change   Del reset   Esc back",
                Kind::Several | Kind::Text => "↑↓ move   Enter open   Del reset   Esc back",
                Kind::Switch => "↑↓ move   Enter change   Del reset   Esc back",
            },
            _ => "↑↓ options   ←→ switch   Enter select   Esc back",
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, values: &Values, default_name: &str) {
        let width = usize::from(area.width);
        let mut lines = Vec::new();
        // What has to be seen, from the field to what is selected in its list.
        let mut shown = 0..0;
        for field in Field::all(values, self.is_video) {
            let is_focused = self.focus == Focus::Field(field);
            let open = self.open.as_ref().filter(|_| is_focused);
            if is_focused {
                shown = lines.len()..lines.len() + 1;
            }
            lines.push(view_field(
                field,
                values,
                default_name,
                is_focused,
                open,
                width,
            ));
            if let Some(Open::List(selected)) = open {
                shown.end = lines.len() + selected + 1;
                lines.extend(view_choices(field, values, *selected));
            }
        }

        let [fields, _, buttons] = Layout::vertical([
            Constraint::Max(lines.len() as u16),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let height = usize::from(fields.height);
        if shown.is_empty() {
            // The buttons are below everything.
            self.scroll = lines.len();
        } else {
            self.scroll = self.scroll.min(shown.start);
            self.scroll = self.scroll.max(shown.end.saturating_sub(height));
        }
        self.scroll = self.scroll.min(lines.len().saturating_sub(height));
        let lines: Vec<_> = lines.into_iter().skip(self.scroll).take(height).collect();
        frame.render_widget(Paragraph::new(lines), fields);

        let names = if self.is_video {
            [" Start recording ", " Back "]
        } else {
            [" Watch ", " Record "]
        };
        let button = |name: &'static str, focus| {
            let span = Span::raw(name);
            if self.focus == focus {
                span.bold().reversed()
            } else {
                span
            }
        };
        let line = Line::from(vec![
            Span::raw(" "),
            button(names[0], Focus::First),
            Span::raw("  "),
            button(names[1], Focus::Second),
        ]);
        frame.render_widget(line, buttons);
    }
}

fn view_field(
    field: Field,
    values: &Values,
    default_name: &str,
    is_focused: bool,
    open: Option<&Open>,
    width: usize,
) -> Line<'static> {
    let mark = if is_focused { "› " } else { "  " };
    let label = format!("{mark}{:<1$}", field.name(), LABEL_WIDTH - 2);
    let mut spans = vec![if is_focused {
        Span::raw(label).bold()
    } else {
        Span::raw(label).dim()
    }];
    if let Some(Open::Text(text)) = open {
        spans.extend(caret(text, width.saturating_sub(LABEL_WIDTH + 1)));
        return Line::from(spans);
    }
    let value = field.value(values, default_name);
    let value = match field.kind() {
        Kind::Number if is_focused => format!("‹ {value} ›"),
        Kind::List | Kind::Several if is_focused => {
            format!("{value} {}", if open.is_some() { "▴" } else { "▾" })
        }
        _ => value,
    };
    let style = if is_focused {
        Style::new().bold()
    } else {
        Style::new()
    };
    spans.push(Span::styled(value, style));
    let help = field.help(values);
    if is_focused && open.is_none() && !help.is_empty() {
        let used = Line::from(spans.clone()).width();
        spans.push(Span::raw(
            " ".repeat(HELP_COLUMN.saturating_sub(used).max(2)),
        ));
        spans.push(Span::raw(help).dim());
    }
    Line::from(spans)
}

fn view_choices(field: Field, values: &Values, selected: usize) -> Vec<Line<'static>> {
    let choices = field.choices(values);
    let is_several = field.kind() == Kind::Several;
    let name_width = choices.iter().map(|choice| choice.name.chars().count());
    let name_width = name_width.max().unwrap_or(0) + 3;
    let lines = choices.into_iter().enumerate().map(|(i, choice)| {
        let is_selected = i == selected;
        let mark = if is_selected { "› " } else { "  " };
        let ticked = match (is_several, choice.chosen) {
            (true, true) => "[x] ",
            (true, false) => "[ ] ",
            (false, true) => "• ",
            (false, false) => "  ",
        };
        let name = format!("{mark}{ticked}{:<name_width$}", choice.name);
        let style = if is_selected {
            Style::new().bold()
        } else {
            Style::new()
        };
        Line::from(vec![
            Span::raw(" ".repeat(LABEL_WIDTH)),
            Span::styled(name, style),
            Span::raw(choice.help).dim(),
        ])
    });
    lines.collect()
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::Value;

    use super::*;
    use crate::changes::Mod;
    use crate::dance::Style as Dance;
    use crate::launcher::saved::Saved;

    const LENGTH_MS: u32 = 92_000;

    struct Test {
        page: Page,
        values: Values,
    }

    impl Test {
        fn new() -> Self {
            Self {
                page: Page::default(),
                values: Values::from_saved(&Saved::from_json(&Value::Null)),
            }
        }

        fn press(&mut self, code: KeyCode) -> Result<Option<Action>, String> {
            self.page
                .key(code.into(), &mut self.values, "Title.mp4", LENGTH_MS)
        }

        fn focus(&mut self, field: Field) {
            self.page.focus = Focus::Field(field);
        }

        fn screen(&mut self, height: u16) -> String {
            let mut terminal = Terminal::new(TestBackend::new(90, height)).unwrap();
            let draw = |frame: &mut Frame| {
                let area = frame.area();
                self.page.draw(frame, area, &self.values, "Title.mp4");
            };
            terminal.draw(draw).unwrap();
            terminal.backend().to_string()
        }
    }

    #[test]
    fn enter_watches_and_recording_shows_more() {
        let mut test = Test::new();
        assert_eq!(test.press(KeyCode::Enter), Ok(Some(Action::Watch)));
        assert!(!test.screen(30).contains("Resolution"));
        let _ = test.press(KeyCode::Right);
        assert_eq!(test.press(KeyCode::Enter), Ok(None));
        assert!(test.screen(30).contains("Resolution"));
        assert!(test.screen(30).contains("Title.mp4"));
        assert_eq!(test.press(KeyCode::Enter), Ok(Some(Action::Record)));
        assert_eq!(test.press(KeyCode::Esc), Ok(None));
        assert_eq!(test.press(KeyCode::Esc), Ok(Some(Action::Back)));
    }

    #[test]
    fn down_goes_through_everything() {
        let mut test = Test::new();
        for field in Field::all(&test.values, false) {
            let _ = test.press(KeyCode::Down);
            assert_eq!(test.page.focus, Focus::Field(field));
        }
        let _ = test.press(KeyCode::Down);
        assert_eq!(test.page.focus, Focus::First);
        let _ = test.press(KeyCode::Up);
        assert_eq!(test.page.focus, Focus::Field(Field::Hud));
    }

    #[test]
    fn lists_only_change_with_enter() {
        let mut test = Test::new();
        test.focus(Field::Dance);
        for key in [KeyCode::Enter, KeyCode::Down, KeyCode::Esc] {
            let _ = test.press(key);
        }
        assert_eq!(test.values.dance.style, Dance::Spline);
        for key in [KeyCode::Enter, KeyCode::Down, KeyCode::Enter] {
            let _ = test.press(key);
        }
        assert_eq!(test.values.dance.style, Dance::Flower);
        assert_eq!(test.page.open, None);
    }

    #[test]
    fn several_mods_can_be_chosen() {
        let mut test = Test::new();
        test.focus(Field::Mods);
        for key in [
            KeyCode::Enter,
            KeyCode::Enter,
            KeyCode::Up,
            KeyCode::Char(' '),
            KeyCode::Esc,
        ] {
            let _ = test.press(key);
        }
        let mods: Vec<_> = test.values.changes.mods.iter().collect();
        assert_eq!(mods, [Mod::Mirror, Mod::Chaos]);
        assert!(test.screen(30).contains("Mirror, Chaos"));
    }

    #[test]
    fn values_can_be_typed() {
        let mut test = Test::new();
        test.focus(Field::Speed);
        for letter in "1.33".chars() {
            let _ = test.press(KeyCode::Char(letter));
        }
        let _ = test.press(KeyCode::Down);
        assert_eq!(test.values.changes.speed, 1.33);
        assert_eq!(test.page.focus, Focus::Field(Field::Pitch));
        let _ = test.press(KeyCode::Char('7'));
        assert!(test.press(KeyCode::Enter).is_err());
        // It is still there to be corrected.
        assert_eq!(test.page.open, Some(Open::Text("7".to_owned())));
        assert_eq!(test.values.changes.pitch, 1.0);
    }

    #[test]
    fn small_terminals_scroll() {
        let mut test = Test::new();
        assert!(test.screen(8).contains("Watch"));
        for field in Field::all(&test.values, false) {
            test.focus(field);
            let screen = test.screen(8);
            assert!(screen.contains(&format!("› {}", field.name())), "{screen}");
        }
        test.focus(Field::Dance);
        let _ = test.press(KeyCode::Enter);
        let _ = test.press(KeyCode::Up);
        assert!(test.screen(8).contains("› "), "{}", test.screen(8));
        assert!(test.screen(8).contains("Linear"));
        // There is no room for anything here, but it shouldn't crash.
        test.screen(1);
    }
}
