//! The things in the launcher that can be clicked or dragged.

use std::ops::Range;

use glam::{Vec2, Vec4};

use crate::ui::theme::{BACKGROUND, BORDER, FAINT, HOVER, MUTED, RAISED, SEGMENT, TEXT, TRACK};
use crate::ui::{Align, Mouse, Rect, Response, Style, Ui, Weight};

/// What most things are written in, and what stands out from that.
pub const LABEL: Style = Style::new(13.5, Weight::Regular, MUTED);
pub const VALUE: Style = Style::new(13.5, Weight::Regular, TEXT);
/// For details.
pub const SMALL: Style = Style::new(12.0, Weight::Regular, MUTED);

pub const SWITCH_WIDTH: f32 = 38.0;
const TIME_HEIGHT: f32 = 22.0;

/// A list that can be longer than the room there is for it.
pub struct Scroll {
    name: &'static str,
    target: f32,
    /// How far down it is.
    pub position: f32,
}

impl Scroll {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            target: 0.0,
            position: 0.0,
        }
    }

    /// Moves so that something in the list can be seen.
    pub fn show(&mut self, top: f32, height: f32, area_height: f32) {
        let lowest = top + height - area_height;
        self.target = self.target.clamp(lowest.min(top), top);
    }

    /// Has to be called for every frame. Something inside of it that can also be
    /// scrolled has to come first.
    pub fn update(&mut self, ui: &mut Ui, area: Rect, content_height: f32) {
        let height = area.size().y;
        let furthest = (content_height - height).max(0.0);
        if furthest > 0.0 && ui.mouse.position.is_some_and(|mouse| area.contains(mouse)) {
            self.target += std::mem::take(&mut ui.mouse.scroll);
        }
        self.target = self.target.clamp(0.0, furthest);
        self.position = ui.ease((self.name, 0), self.target).clamp(0.0, furthest);
        if furthest > 0.0 {
            let length = (height * height / content_height).max(24.0);
            let top = area.min.y + (height - length) * self.position / furthest;
            let bar = Rect::new(area.max.x - 5.0, top, 3.0, length);
            ui.fill(bar, 1.5, SEGMENT);
        }
    }
}

/// How lit up something is, from 0 to 1. `id` is where it is, as there could be
/// others with the same name.
fn light(ui: &mut Ui, name: &'static str, id: Vec2, response: Response) -> f32 {
    let on = response.hovered || response.pressed;
    let id = id.x as usize + ((id.y as usize) << 16);
    ui.ease((name, id), f32::from(on))
}

/// Text that lights up under the mouse. Returns whether it was clicked.
pub fn text_button(ui: &mut Ui, text: &'static str, x: f32, y: f32, align: Align) -> bool {
    let width = ui.width(text, LABEL);
    let left = match align {
        Align::Left => x,
        Align::Centre => x - width / 2.0,
        Align::Right => x - width,
    };
    let area = Rect::new(left - 10.0, y - 16.0, width + 20.0, 32.0);
    let response = ui.button(area);
    let light = light(ui, text, area.min, response);
    ui.fill(area, 7.0, HOVER.with_w(HOVER.w * light));
    let style = Style {
        colour: MUTED.lerp(TEXT, light),
        ..LABEL
    };
    ui.text(text, left, y, Align::Left, width + 1.0, style);
    response.clicked
}

/// A button that stands out, and even more so if it is the `main` one.
pub fn big_button(ui: &mut Ui, area: Rect, text: &'static str, main: bool, enabled: bool) -> bool {
    let response = if enabled {
        ui.button(area)
    } else {
        Response::default()
    };
    let light = light(ui, if main { "main" } else { "other" }, area.min, response);
    let (colour, text_colour) = match (main, enabled) {
        (true, true) => (TEXT.lerp(Vec4::ONE, light), BACKGROUND),
        (_, false) => (RAISED, FAINT),
        (false, true) => (RAISED.lerp(SEGMENT, light), TEXT),
    };
    let down = if response.pressed { 1.0 } else { 0.0 };
    let place = Rect::new(area.min.x, area.min.y + down, area.size().x, area.size().y);
    ui.fill(place, 10.0, colour);
    let weight = if main {
        Weight::SemiBold
    } else {
        Weight::Medium
    };
    let style = Style::new(14.5, weight, text_colour);
    let (middle, width) = (place.centre(), area.size().x);
    ui.text(text, middle.x, middle.y, Align::Centre, width, style);
    response.clicked
}

/// `part` is how far along it is, or `None` if it can't be used. Returns how
/// far along it is being dragged to, if it is.
pub fn slider(
    ui: &mut Ui,
    name: &'static str,
    x: f32,
    y: f32,
    width: f32,
    part: Option<f32>,
) -> Option<f32> {
    let track = Rect::new(x, y - 2.0, width, 4.0);
    ui.fill(track, 2.0, SEGMENT);
    let part = part?;
    let area = Rect {
        min: track.min - Vec2::new(8.0, 12.0),
        max: track.max + Vec2::new(8.0, 12.0),
    };
    let response = ui.button(area);
    let light = light(ui, name, Vec2::ZERO, response);
    let end = x + part * width;
    ui.fill(Rect::new(x, y - 2.0, end - x, 4.0), 2.0, TEXT);
    let radius = 7.0 + 1.5 * light;
    let thumb = Rect::new(end - radius, y - radius, 2.0 * radius, 2.0 * radius);
    ui.fill(thumb, radius, TEXT);

    // A quick click can be over before there is a frame to see it held in.
    let [from, to] = match ui.mouse.click {
        Some(ends) => ends,
        None => [ui.mouse.pressed_at?, ui.mouse.position?],
    };
    let part = (to.x - track.min.x) / width;
    (area.contains(from) && ui.clip.contains(from)).then(|| part.clamp(0.0, 1.0))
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

/// What is being dragged on a timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    Start,
    End,
    /// Where it is playing.
    Now,
}

/// What is being dragged, and how far from its middle the mouse took hold of it.
pub type Grab = (Handle, f32);

/// Shows how far along something is, and chooses which part of it to play by
/// its start and end. Returns what is being dragged, and where to.
pub fn timeline(
    ui: &mut Ui,
    x: f32,
    y: f32,
    width: f32,
    ends: [f32; 2],
    now: f32,
    grab: &mut Option<Grab>,
) -> Option<(Handle, f32)> {
    let area = Rect::new(x - 8.0, y - TIME_HEIGHT / 2.0, width + 16.0, TIME_HEIGHT);
    let response = ui.button(area);
    let [start, end] = ends.map(|part| x + part * width);
    let now = (x + now * width).clamp(start, end);
    let line = |from: f32, to: f32| Rect::new(from, y - 2.0, to - from, 4.0);
    ui.fill(line(x, x + width), 2.0, SEGMENT);
    ui.fill(line(start, end), 2.0, FAINT);
    ui.fill(line(start, now), 2.0, TEXT);

    // It can be clicked anywhere, so it shows where it is under the mouse.
    let is_dragged = matches!(grab, Some((Handle::Now, _)));
    let light = ui.ease(
        ("now", 0),
        f32::from(response.hovered || response.pressed || is_dragged),
    );
    let radius = 6.0 * light;
    let thumb = Rect::new(now - radius, y - radius, 2.0 * radius, 2.0 * radius);
    ui.fill(thumb, radius, TEXT);

    let over = ui.mouse.position.filter(|_| response.hovered);
    let near = over.map(|mouse| handle_at(mouse.x, [start, end]));
    for (which, middle) in [(Handle::Start, start), (Handle::End, end)] {
        let on = near == Some(which) || grab.is_some_and(|(held, _)| held == which);
        let id = usize::from(which == Handle::End);
        let half_width = 3.0 + ui.ease(("end", id), f32::from(on));
        let bar = Rect::new(middle - half_width, y - 9.0, 2.0 * half_width, 18.0);
        ui.fill(bar, 3.0, TEXT);
    }
    let (which, to) = drag(&ui.mouse, area, [start, end], grab)?;
    Some((which, ((to - x) / width).clamp(0.0, 1.0)))
}

fn handle_at(x: f32, [start, end]: [f32; 2]) -> Handle {
    let [from_start, from_end] = [start, end].map(|end| (x - end).abs());
    match from_start.min(from_end) {
        ..=8.0 if from_start <= from_end => Handle::Start,
        ..=8.0 => Handle::End,
        _ => Handle::Now,
    }
}

/// Which handle is being dragged, and where to.
fn drag(
    mouse: &Mouse,
    area: Rect,
    ends: [f32; 2],
    grab: &mut Option<Grab>,
) -> Option<(Handle, f32)> {
    // It stays the same one until it is let go of, however far it goes.
    let current = grab.take();
    let from = mouse.click.map(|[from, _]| from).or(mouse.pressed_at);
    let from = from.filter(|&from| area.contains(from))?;
    let (which, offset) = current.unwrap_or_else(|| {
        let which = handle_at(from.x, ends);
        let offset = match which {
            Handle::Start => from.x - ends[0],
            Handle::End => from.x - ends[1],
            Handle::Now => 0.0,
        };
        (which, offset)
    });
    if mouse.click.is_none() {
        *grab = Some((which, offset));
    }
    let to = mouse.click.map(|[_, to]| to).or(mouse.position)?;
    Some((which, to.x - offset))
}

/// A switch. It only shows whether it is on, as what is around it can usually be
/// clicked too.
pub fn switch(ui: &mut Ui, name: &'static str, x: f32, y: f32, on: bool) {
    let on = ui.ease((name, 0), f32::from(on));
    let area = Rect::new(x, y - 11.0, SWITCH_WIDTH, 22.0);
    ui.fill(area, 11.0, SEGMENT.lerp(TEXT, on));
    let thumb = Rect::new(x + 3.0 + 16.0 * on, y - 8.0, 16.0, 16.0);
    ui.fill(thumb, 8.0, MUTED.lerp(BACKGROUND, on));
}

/// Something that can be turned on or off, next to others. Returns how wide it
/// is, or `None` if there isn't room for it before `right`.
pub fn chip(
    ui: &mut Ui,
    name: &str,
    id: usize,
    corner: Vec2,
    right: f32,
    on: bool,
) -> Option<(f32, Response)> {
    const STYLE: Style = Style::new(12.0, Weight::Medium, TEXT);
    let width = ui.width(name, STYLE) + 22.0;
    if corner.x + width > right {
        return None;
    }
    let area = Rect::new(corner.x, corner.y, width, 30.0);
    let response = ui.button(area);
    let light = ui.ease(
        ("chip", id),
        f32::from(response.hovered || response.pressed),
    );
    let on = ui.ease(("chip on", id), f32::from(on));
    ui.fill(area, 8.0, RAISED.lerp(TEXT, on));
    let style = Style {
        colour: MUTED.lerp(TEXT, light).lerp(BACKGROUND, on),
        ..STYLE
    };
    let middle = area.centre();
    ui.text(name, middle.x, middle.y, Align::Centre, width, style);
    Some((width, response))
}

/// Opens a menu. `open` is whether it is.
pub fn dropdown(ui: &mut Ui, area: Rect, id: usize, chosen: &str, open: bool) -> bool {
    let response = ui.button(area);
    let on = open || response.hovered || response.pressed;
    let light = ui.ease(("dropdown", id), f32::from(on));
    ui.fill(area, 8.0, RAISED.lerp(SEGMENT, light));
    let y = area.centre().y;
    let width = area.size().x - 40.0;
    ui.text(chosen, area.min.x + 12.0, y, Align::Left, width, VALUE);
    let style = Style::new(8.0, Weight::Regular, FAINT.lerp(TEXT, light));
    ui.text("▼", area.max.x - 12.0, y, Align::Right, 12.0, style);
    response.clicked
}

/// A few choices next to each other. Returns one that is clicked, even if it is
/// chosen already.
pub fn segments(
    ui: &mut Ui,
    name: &'static str,
    area: Rect,
    choices: &[&str],
    chosen: Option<usize>,
) -> Option<usize> {
    ui.fill(area, 9.0, TRACK);
    ui.outline(area, 9.0, BORDER);
    let inside = area.shrink(3.0);
    let width = inside.size().x / choices.len() as f32;
    let place = |i: f32| {
        Rect::new(
            inside.min.x + i * width,
            inside.min.y,
            width,
            inside.size().y,
        )
    };
    if let Some(chosen) = chosen {
        let position = ui.ease((name, usize::MAX), chosen as f32);
        ui.fill(place(position), 7.0, SEGMENT);
    }
    let mut clicked = None;
    for (i, choice) in choices.iter().enumerate() {
        let area = place(i as f32);
        let response = ui.button(area);
        if response.clicked {
            clicked = Some(i);
        }
        let on = Some(i) == chosen || response.hovered || response.pressed;
        let light = ui.ease((name, i), f32::from(on));
        let style = Style {
            colour: MUTED.lerp(TEXT, light),
            ..LABEL
        };
        let middle = area.centre();
        ui.text(
            choice,
            middle.x,
            middle.y,
            Align::Centre,
            width - 6.0,
            style,
        );
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_handle_is_dragged_until_it_is_let_go_of() {
        let area = Rect::new(0.0, 0.0, 100.0, 20.0);
        let at = |x| Vec2::new(x, 10.0);
        let mut grab = None;
        let mut mouse = Mouse {
            pressed_at: Some(at(12.0)),
            position: Some(at(12.0)),
            ..Mouse::default()
        };
        let mut drag = |mouse: &Mouse, ends| drag(mouse, area, ends, &mut grab);
        // Taking hold of it doesn't move it.
        assert_eq!(drag(&mouse, [10.0, 90.0]), Some((Handle::Start, 10.0)));
        // Even if it is unknown where the mouse is for a moment.
        mouse.position = None;
        assert_eq!(drag(&mouse, [10.0, 90.0]), None);
        // The other end is closer to where it was pressed now.
        mouse.position = Some(at(85.0));
        assert_eq!(drag(&mouse, [80.0, 14.0]), Some((Handle::Start, 83.0)));
        mouse.click = mouse.pressed_at.take().map(|from| [from, at(88.0)]);
        assert_eq!(drag(&mouse, [80.0, 14.0]), Some((Handle::Start, 86.0)));
        mouse.click = Some([at(95.0), at(70.0)]);
        assert_eq!(drag(&mouse, [10.0, 90.0]), Some((Handle::End, 65.0)));
        mouse.click = Some([at(200.0), at(70.0)]);
        assert_eq!(drag(&mouse, [10.0, 90.0]), None);
    }

    #[test]
    fn clicking_between_the_ends_goes_there() {
        let area = Rect::new(0.0, 0.0, 100.0, 20.0);
        let mouse = Mouse {
            click: Some([Vec2::new(40.0, 10.0); 2]),
            ..Mouse::default()
        };
        let dragged = drag(&mouse, area, [10.0, 90.0], &mut None);
        assert_eq!(dragged, Some((Handle::Now, 40.0)));
    }

    #[test]
    fn sliders_stick_to_the_default() {
        assert_eq!(value_at(0.0, 10.0..20.0, 15.0), 10.0);
        assert_eq!(value_at(0.52, 10.0..20.0, 15.0), 15.0);
        assert_eq!(value_at(0.6, 10.0..20.0, 15.0), 16.0);
        assert_eq!(value_at(1.0, 10.0..20.0, 15.0), 20.0);
    }
}
