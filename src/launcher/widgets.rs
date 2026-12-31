//! The things in the launcher that can be clicked or dragged.

use std::ops::{Range, RangeInclusive};

use glam::Vec2;

use crate::ui::theme::{BACKGROUND, BORDER, HOVER, MUTED, SEGMENT, TEXT, TRACK};
use crate::ui::{Align, Mouse, Rect, Style, Ui, Weight};

pub const SMALL: Style = Style::new(12.0, Weight::Regular, MUTED);

pub const SWITCH_WIDTH: f32 = 32.0;

/// Text that lights up under the mouse. Returns whether it was clicked.
pub fn text_button(ui: &mut Ui, text: &str, x: f32, y: f32) -> bool {
    let width = ui.width(text, SMALL);
    let area = Rect::new(x - 8.0, y - 13.0, width + 16.0, 26.0);
    let response = ui.button(area, area);
    let bright = response.hovered || response.pressed;
    if bright {
        ui.fill(area, 6.0, HOVER);
    }
    let style = Style {
        colour: if bright { TEXT } else { MUTED },
        ..SMALL
    };
    ui.text(text, x, y, Align::Left, width + 1.0, style);
    response.clicked
}

/// `part` is how far along it is, or `None` if it can't be used. Returns how
/// far along it is being dragged to, if it is.
pub fn slider(ui: &mut Ui, x: f32, y: f32, width: f32, part: Option<f32>) -> Option<f32> {
    let track = Rect::new(x, y - 2.0, width, 4.0);
    ui.fill(track, 2.0, SEGMENT);
    let part = part?;
    let end = track.min.x + part * width;
    let filled = Rect {
        min: track.min,
        max: Vec2::new(end, track.max.y),
    };
    ui.fill(filled, 2.0, MUTED);
    ui.fill(Rect::new(end - 6.0, y - 6.0, 12.0, 12.0), 6.0, TEXT);

    let area = Rect {
        min: track.min - Vec2::new(8.0, 12.0),
        max: track.max + Vec2::new(8.0, 12.0),
    };
    ui.button(area, area);
    // A quick click can be over before there is a frame to see it held in.
    let [from, to] = match ui.mouse.click {
        Some(ends) => ends,
        None => [ui.mouse.pressed_at?, ui.mouse.position?],
    };
    let part = (to.x - track.min.x) / width;
    area.contains(from).then(|| part.clamp(0.0, 1.0))
}

/// How wide the buttons to change a number are.
pub const STEPPER_WIDTH: f32 = 60.0;

/// Changes a number with a button on each side of it. Returns what it changes
/// to.
pub fn stepper(
    ui: &mut Ui,
    x: f32,
    y: f32,
    value: usize,
    range: RangeInclusive<usize>,
) -> Option<usize> {
    let area = Rect::new(x, y - 13.0, STEPPER_WIDTH, 26.0);
    ui.fill(area, 7.0, TRACK);
    ui.outline(area, 7.0, BORDER);
    let mut changed = None;
    for (text, left, next) in [
        ("−", x, value.checked_sub(1)),
        ("+", x + STEPPER_WIDTH - 22.0, value.checked_add(1)),
    ] {
        let button = Rect::new(left, y - 13.0, 22.0, 26.0);
        let next = next.filter(|next| range.contains(next));
        let mut colour = SEGMENT;
        if next.is_some() {
            let response = ui.button(button, button);
            let bright = response.hovered || response.pressed;
            colour = if bright { TEXT } else { MUTED };
            if response.clicked {
                changed = next;
            }
        }
        let style = Style { colour, ..SMALL };
        ui.text(text, button.centre().x, y, Align::Centre, 22.0, style);
    }
    let style = Style {
        colour: TEXT,
        ..SMALL
    };
    let text = value.to_string();
    ui.text(&text, area.centre().x, y, Align::Centre, 20.0, style);
    changed
}

/// Chooses part of something, by where it starts and ends. `dragged` is which of
/// them is being dragged. Returns where that is being dragged to.
pub fn range_slider(
    ui: &mut Ui,
    x: f32,
    y: f32,
    width: f32,
    ends: [f32; 2],
    dragged: &mut Option<usize>,
) -> Option<(usize, f32)> {
    let [start, end] = ends.map(|part| x + part * width);
    ui.fill(Rect::new(x, y - 2.0, width, 4.0), 2.0, SEGMENT);
    ui.fill(Rect::new(start, y - 2.0, end - start, 4.0), 2.0, MUTED);
    for end in [start, end] {
        ui.fill(Rect::new(end - 3.0, y - 8.0, 6.0, 16.0), 3.0, TEXT);
    }

    let area = Rect::new(x - 8.0, y - 14.0, width + 16.0, 28.0);
    ui.button(area, area);
    let (which, to) = drag_end(&ui.mouse, area, [start, end], dragged)?;
    Some((which, ((to - x) / width).clamp(0.0, 1.0)))
}

/// Which of two ends is being dragged, and where to.
fn drag_end(
    mouse: &Mouse,
    area: Rect,
    ends: [f32; 2],
    dragged: &mut Option<usize>,
) -> Option<(usize, f32)> {
    // It stays the same one until it is let go of, however far it goes.
    let current = dragged.take();
    let from = mouse.click.map(|[from, _]| from).or(mouse.pressed_at);
    let from = from.filter(|&from| area.contains(from))?;
    let [start, end] = ends.map(|x| (from.x - x).abs());
    let which = current.unwrap_or(usize::from(start > end));
    if mouse.click.is_none() {
        *dragged = Some(which);
    }
    let to = mouse.click.map(|[_, to]| to).or(mouse.position)?;
    Some((which, to.x))
}

/// The value that is `part` of the way along a range. It is easy to get back to
/// the default.
pub fn value_at(part: f32, range: Range<f32>, default: f32) -> f32 {
    let length = range.end - range.start;
    let default_part = (default - range.start) / length;
    if (part - default_part).abs() < 0.04 {
        default
    } else {
        range.start + part * length
    }
}

/// `on` is between 0 and 1 while it is moving.
pub fn switch(ui: &mut Ui, x: f32, y: f32, on: f32) {
    let area = Rect::new(x, y - 9.0, SWITCH_WIDTH, 18.0);
    ui.fill(area, 5.0, TRACK.lerp(TEXT, on));
    ui.outline(area, 5.0, SEGMENT.lerp(TEXT, on));
    let thumb = Rect::new(x + 3.0 + 14.0 * on, y - 6.0, 12.0, 12.0);
    ui.fill(thumb, 3.0, MUTED.lerp(BACKGROUND, on));
}

/// A small square with a tick in it, or empty if it isn't on.
pub fn tick_box(ui: &mut Ui, centre: Vec2, on: bool, bright: bool) {
    let area = Rect::new(centre.x - 7.0, centre.y - 7.0, 14.0, 14.0);
    ui.fill(area, 4.0, if on { TEXT } else { TRACK });
    let border = if on || bright { TEXT } else { MUTED };
    ui.outline(area, 4.0, border);
    if on {
        let style = Style::new(10.0, Weight::SemiBold, BACKGROUND);
        ui.text("✓", centre.x, centre.y, Align::Centre, 14.0, style);
    }
}

/// A few choices next to each other, which end at `right`. Returns one that is
/// clicked, unless it is chosen already.
pub fn segments(
    ui: &mut Ui,
    right: f32,
    y: f32,
    names: &[String],
    chosen: Option<usize>,
) -> Option<usize> {
    let widths = names.iter().map(|name| ui.width(name, SMALL) + 20.0);
    let widths: Vec<_> = widths.collect();
    let width = widths.iter().sum::<f32>() + 4.0;
    let track = Rect::new(right - width, y - 14.0, width, 28.0);
    ui.fill(track, 7.0, TRACK);
    ui.outline(track, 7.0, BORDER);
    let mut clicked = None;
    let mut left = track.min.x + 2.0;
    for (i, (name, width)) in names.iter().zip(widths).enumerate() {
        let option = Rect::new(left, y - 12.0, width, 24.0);
        let response = ui.button(option, option);
        let is_chosen = Some(i) == chosen;
        if is_chosen {
            ui.fill(option, 5.0, SEGMENT);
        } else if response.clicked {
            clicked = Some(i);
        }
        let bright = is_chosen || response.hovered || response.pressed;
        let style = Style {
            colour: if bright { TEXT } else { MUTED },
            ..SMALL
        };
        ui.text(name, option.centre().x, y, Align::Centre, width, style);
        left += width;
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_end_is_dragged_until_it_is_let_go_of() {
        let area = Rect::new(0.0, 0.0, 100.0, 20.0);
        let at = |x| Vec2::new(x, 10.0);
        let mut dragged = None;
        let mut mouse = Mouse {
            pressed_at: Some(at(12.0)),
            position: Some(at(12.0)),
            ..Mouse::default()
        };
        let mut drag = |mouse: &Mouse, ends| drag_end(mouse, area, ends, &mut dragged);
        assert_eq!(drag(&mouse, [10.0, 90.0]), Some((0, 12.0)));
        // Even if it is unknown where the mouse is for a moment.
        mouse.position = None;
        assert_eq!(drag(&mouse, [12.0, 90.0]), None);
        // The other end is closer to where it was pressed now.
        mouse.position = Some(at(85.0));
        assert_eq!(drag(&mouse, [80.0, 20.0]), Some((0, 85.0)));
        mouse.click = mouse.pressed_at.take().map(|from| [from, at(88.0)]);
        assert_eq!(drag(&mouse, [80.0, 20.0]), Some((0, 88.0)));
        mouse.click = Some([at(75.0), at(70.0)]);
        assert_eq!(drag(&mouse, [10.0, 90.0]), Some((1, 70.0)));
        mouse.click = Some([at(200.0), at(70.0)]);
        assert_eq!(drag(&mouse, [10.0, 90.0]), None);
    }

    #[test]
    fn sliders_stick_to_the_default() {
        assert_eq!(value_at(0.0, 10.0..20.0, 15.0), 10.0);
        assert_eq!(value_at(0.52, 10.0..20.0, 15.0), 15.0);
        assert_eq!(value_at(0.6, 10.0..20.0, 15.0), 16.0);
        assert_eq!(value_at(1.0, 10.0..20.0, 15.0), 20.0);
    }
}
