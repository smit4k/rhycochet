//! A line of text that can be typed in. There is no moving around in it, so
//! typing is always at the end.

use std::time::{Duration, Instant};

use crate::ui::theme::{BORDER, MUTED, TEXT};
use crate::ui::{Align, Rect, Style, Ui};

const STYLE: Style = Style::new(15.0, TEXT);
/// How long the cursor is shown for, and then hidden for.
const BLINK: Duration = Duration::from_millis(530);

pub struct TextBox {
    text: String,
    /// Whether all of it is selected, so that it is replaced by what is typed.
    selected: bool,
    /// The cursor stays visible for a moment after this.
    changed: Instant,
}

impl TextBox {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            selected: false,
            changed: Instant::now(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.deselect();
    }

    pub fn select_all(&mut self) {
        self.selected = !self.text.is_empty();
    }

    pub fn deselect(&mut self) {
        self.selected = false;
        self.changed = Instant::now();
    }

    /// Adds to the end, or replaces everything if it is selected.
    pub fn add(&mut self, typed: &str) {
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() {
            return;
        }
        if self.selected {
            self.text.clear();
        }
        self.text += &typed;
        // Spaces before anything else don't do anything.
        if self.text.trim().is_empty() {
            self.text.clear();
        }
        self.deselect();
    }

    /// Takes away the last character, or everything if it is selected.
    pub fn delete(&mut self) {
        if self.selected {
            self.text.clear();
        } else {
            self.text.pop();
        }
        self.deselect();
    }

    /// `hint` is shown while there is nothing in it.
    pub fn view(&self, ui: &mut Ui, area: Rect, hint: &str) {
        let (x, y) = (area.min.x, area.centre().y);
        let width = area.size().x;
        let mut end = x;
        if self.text.is_empty() {
            let style = Style {
                colour: MUTED,
                ..STYLE
            };
            ui.text(hint, x, y, Align::Left, width, style);
        } else {
            end += ui.width(&self.text, STYLE).min(width) + 1.0;
            if self.selected {
                let back = Rect::new(x - 2.0, y - 11.0, end - x + 3.0, 22.0);
                ui.fill(back, 2.0, BORDER.lerp(TEXT, 0.25));
            }
            ui.text(&self.text, x, y, Align::Left, width, STYLE);
        }
        if !self.selected && is_shown(self.changed.elapsed()) {
            let left = if self.text.is_empty() { x - 3.0 } else { end };
            ui.fill(Rect::new(left, y - 9.0, 1.0, 18.0), 0.0, TEXT);
        }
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
        text_box.delete();
        assert_eq!(text_box.text(), "apoll");
        text_box.select_all();
        // Such as from holding Ctrl.
        text_box.add("\u{1}");
        text_box.add("b");
        text_box.add("c");
        assert_eq!(text_box.text(), "bc");
        text_box.select_all();
        text_box.delete();
        assert_eq!(text_box.text(), "");
    }

    #[test]
    fn deselecting_keeps_the_text() {
        let mut text_box = typed("a");
        text_box.select_all();
        text_box.deselect();
        text_box.add("b");
        assert_eq!(text_box.text(), "ab");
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
