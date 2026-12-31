//! A line of text that can be typed in.

use std::ops::Range;
use std::time::{Duration, Instant};

use crate::ui::theme::{BORDER, MUTED, TEXT};
use crate::ui::{Align, Rect, Style, Ui};

const STYLE: Style = Style::new(15.0, TEXT);
/// How long the cursor is shown for, and then hidden for.
const BLINK: Duration = Duration::from_millis(530);

/// Where the cursor can go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Left,
    Right,
    /// Past the word before it, or after it.
    WordLeft,
    WordRight,
    Start,
    End,
}

pub struct TextBox {
    text: String,
    /// Where typing goes, in bytes.
    cursor: usize,
    /// What is between this and the cursor is selected.
    anchor: usize,
    /// The cursor stays visible for a moment after this.
    changed: Instant,
}

impl TextBox {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: 0,
            changed: Instant::now(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.go_to(0, false);
    }

    pub fn select_all(&mut self) {
        self.go_to(self.text.len(), false);
        self.anchor = 0;
    }

    pub fn deselect(&mut self) {
        self.go_to(self.cursor, false);
    }

    fn go_to(&mut self, cursor: usize, selecting: bool) {
        self.cursor = cursor;
        if !selecting {
            self.anchor = cursor;
        }
        self.changed = Instant::now();
    }

    fn selected(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    /// Where the cursor would go from where it is now.
    fn target(&self, to: Move) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        match to {
            Move::Left => before.char_indices().last().map_or(0, |(i, _)| i),
            Move::Right => self.cursor + after.chars().next().map_or(0, char::len_utf8),
            Move::WordLeft => {
                let word = before.trim_end();
                let space = word.char_indices().rfind(|(_, c)| c.is_whitespace());
                space.map_or(0, |(i, space)| i + space.len_utf8())
            }
            Move::WordRight => {
                let word = after.find(char::is_whitespace).unwrap_or(after.len());
                self.text.len() - after[word..].trim_start().len()
            }
            Move::Start => 0,
            Move::End => self.text.len(),
        }
    }

    /// Moves the cursor. What it passes is selected if `selecting`.
    pub fn go(&mut self, to: Move, selecting: bool) {
        let selected = self.selected();
        // What is selected has two ends to go to first.
        let target = match to {
            Move::Left if !selecting && !selected.is_empty() => selected.start,
            Move::Right if !selecting && !selected.is_empty() => selected.end,
            _ => self.target(to),
        };
        self.go_to(target, selecting);
    }

    /// Adds something where the cursor is, instead of what is selected.
    pub fn add(&mut self, typed: &str) {
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() {
            return;
        }
        let selected = self.selected();
        let end = selected.start + typed.len();
        self.text.replace_range(selected, &typed);
        self.go_to(end, false);
        // Spaces without anything else don't do anything.
        if self.text.trim().is_empty() {
            self.clear();
        }
    }

    /// Takes away what is selected, or else what is between the cursor and
    /// where it would go.
    pub fn delete(&mut self, to: Move) {
        if self.selected().is_empty() {
            self.go(to, true);
        }
        let selected = self.selected();
        self.text.replace_range(selected.clone(), "");
        self.go_to(selected.start, false);
    }

    /// `hint` is shown while there is nothing in it.
    pub fn view(&self, ui: &mut Ui, area: Rect, hint: &str) {
        let (left, y) = (area.min.x, area.centre().y);
        let room = area.size().x;
        let mut to = |end: usize| ui.width(&self.text[..end], STYLE);
        let selected = self.selected();
        let (cursor, start, end) = (to(self.cursor), to(selected.start), to(selected.end));
        // It moves along if there isn't room for all of the text.
        let x = left - (cursor - room).max(0.0);

        let previous = ui.clip;
        let mut inside = area;
        // There is some room for the cursor at both ends.
        inside.min.x -= 4.0;
        inside.max.x += 4.0;
        ui.clip = inside.overlap(previous);
        if self.text.is_empty() {
            let style = Style {
                colour: MUTED,
                ..STYLE
            };
            ui.text(hint, left, y, Align::Left, room, style);
        }
        if !selected.is_empty() {
            let back = Rect::new(x + start - 1.0, y - 11.0, end - start + 2.0, 22.0);
            ui.fill(back, 2.0, BORDER.lerp(TEXT, 0.25));
        }
        ui.text(&self.text, x, y, Align::Left, f32::INFINITY, STYLE);
        if selected.is_empty() && is_shown(self.changed.elapsed()) {
            // Otherwise it would touch the letter after it.
            let gap = if self.text.is_empty() { -3.0 } else { -1.0 };
            ui.fill(Rect::new(x + cursor + gap, y - 9.0, 1.0, 18.0), 0.0, TEXT);
        }
        ui.clip = previous;
    }
}

/// Whether the cursor is visible this long after something changed.
fn is_shown(elapsed: Duration) -> bool {
    (elapsed.as_millis() / BLINK.as_millis()).is_multiple_of(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> TextBox {
        let mut text_box = TextBox::new();
        text_box.add(text);
        text_box
    }

    #[test]
    fn everything_can_be_replaced_or_deleted() {
        let mut text_box = typed("apollo");
        text_box.delete(Move::Left);
        assert_eq!(text_box.text(), "apoll");
        text_box.select_all();
        // Such as from holding Ctrl.
        text_box.add("\u{1}");
        text_box.add("b");
        text_box.add("c");
        assert_eq!(text_box.text(), "bc");
        text_box.select_all();
        text_box.delete(Move::Left);
        assert_eq!(text_box.text(), "");
        text_box.delete(Move::Left);
        text_box.delete(Move::Right);
        assert_eq!(text_box.text(), "");
    }

    #[test]
    fn typing_goes_where_the_cursor_is() {
        // Some of these are more than one byte.
        let mut text_box = typed("né夜");
        text_box.go(Move::Left, false);
        text_box.go(Move::Left, false);
        text_box.add("o");
        assert_eq!(text_box.text(), "noé夜");
        text_box.delete(Move::Right);
        assert_eq!(text_box.text(), "no夜");
        for _ in 0..3 {
            text_box.go(Move::Right, false);
        }
        text_box.add("!");
        for _ in 0..9 {
            text_box.go(Move::Left, false);
        }
        text_box.add("a");
        assert_eq!(text_box.text(), "ano夜!");
    }

    #[test]
    fn part_can_be_selected() {
        let mut text_box = typed("abcd");
        text_box.go(Move::Left, true);
        text_box.go(Move::Left, true);
        assert_eq!(text_box.selected(), 2..4);
        // This goes to where it starts, not one before that.
        text_box.go(Move::Left, false);
        assert_eq!((text_box.cursor, text_box.selected()), (2, 2..2));
        text_box.go(Move::Start, true);
        text_box.add("x");
        assert_eq!(text_box.text(), "xcd");
        text_box.select_all();
        text_box.deselect();
        text_box.add("e");
        assert_eq!(text_box.text(), "xcde");
    }

    #[test]
    fn words_can_be_passed() {
        let mut text_box = typed("one two  three");
        let mut stops = |to| {
            let mut next = || {
                text_box.go(to, false);
                text_box.cursor
            };
            [next(), next(), next(), next()]
        };
        assert_eq!(stops(Move::WordLeft), [9, 4, 0, 0]);
        assert_eq!(stops(Move::WordRight), [4, 9, 14, 14]);
        text_box.delete(Move::WordLeft);
        assert_eq!(text_box.text(), "one two  ");
    }

    #[test]
    fn spaces_come_after_something() {
        assert_eq!(typed(" ").text(), "");
        assert_eq!(typed("a b").text(), "a b");
    }

    #[test]
    fn cursor_blinks() {
        let at = |ms| is_shown(Duration::from_millis(ms));
        assert_eq!(
            [0, 500, 600, 1000, 1100].map(at),
            [true, true, false, false, true]
        );
    }
}
