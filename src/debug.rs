//! What F3 shows while a map is played: how well it runs, and what is needed to
//! find the same moment again.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use glam::Vec2;

use crate::gpu::Gpu;
use crate::launcher::title;
use crate::render::{Drawn, Stage};
use crate::settings::Graphics;
use crate::ui::{Align, Rect, Style, Ui, Weight, theme};

/// How many bars the graph has, which are a logical pixel wide. With any more,
/// this would cover what is left of the playfield in a window of normal size.
const BARS: usize = 240;
/// How much time each of them is for.
const BAR: Duration = Duration::from_millis(25);
/// Frames shorter than this are never late, as few screens could show it.
const NEVER_LATE_MS: f32 = 4.0;
const GRAPH_HEIGHT: f32 = 40.0;
const LINE_HEIGHT: f32 = 17.0;
const GAP: f32 = 8.0;
const PADDING: f32 = 10.0;
const VALUES_LEFT: f32 = 70.0;

/// How long the last few seconds of frames took. An average hides the few that
/// take much longer, but those are the ones that can be seen.
pub struct FrameTimes {
    start: Instant,
    /// When the last frame was, after `start`.
    last: Option<Duration>,
    /// The longest frame during each part of that time, in milliseconds, with
    /// the newest last.
    bars: VecDeque<f32>,
}

impl FrameTimes {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            last: None,
            bars: VecDeque::with_capacity(BARS),
        }
    }

    pub fn count(&mut self) {
        self.add(self.start.elapsed());
    }

    fn add(&mut self, now: Duration) {
        let Some(last) = self.last.replace(now) else {
            return; // there is nothing to measure from yet
        };
        let ms = (now - last).as_secs_f32() * 1000.0;
        let bar = |time: Duration| time.as_nanos() / BAR.as_nanos();
        if let Some(newest) = self.bars.back_mut() {
            *newest = newest.max(ms);
        } else {
            self.bars.push_back(ms);
        }
        // A long frame fills all of the time that it took.
        for _ in 0..(bar(now) - bar(last)).min(BARS as u128) {
            if self.bars.len() == BARS {
                self.bars.pop_front();
            }
            self.bars.push_back(ms);
        }
    }

    fn worst_ms(&self) -> f32 {
        self.bars.iter().copied().fold(0.0, f32::max)
    }

    fn draw(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, 0.0, theme::TRACK);
        let worst = self.worst_ms();
        let average = self.bars.iter().sum::<f32>() / self.bars.len().max(1) as f32;
        // If they are all alike then they fill half of it.
        let top = worst.max(average * 2.0).max(f32::MIN_POSITIVE);
        let left = area.max.x - self.bars.len() as f32;
        for (i, &ms) in self.bars.iter().enumerate() {
            let height = ms / top * area.size().y;
            let bar = Rect::new(left + i as f32, area.max.y - height, 1.0, height);
            let is_late = ms > (average * 2.0).max(NEVER_LATE_MS);
            ui.fill(bar, 0.0, if is_late { theme::RED } else { theme::MUTED });
        }
    }
}

/// Everything to show.
pub struct Debug<'a> {
    pub title: &'a str,
    pub stage: &'a Stage,
    pub time_ms: f64,
    pub graphics: &'a Graphics,
    pub gpu: &'a Gpu,
    /// What the map is drawn at, which can be scaled to fit the window.
    pub resolution: [u32; 2],
    pub window: [u32; 2],
    pub drawn: Drawn,
    pub samples: u32,
    /// How often there are frames, and how long they take to prepare.
    pub draw: &'a str,
    pub work: &'a str,
    pub times: &'a FrameTimes,
}

impl Debug<'_> {
    pub fn draw(&self, ui: &mut Ui) {
        let groups = [self.frames(), self.display(), self.map(), self.drawing()];
        let lines: usize = groups.iter().map(Vec::len).sum();
        let gaps = groups.len() as f32 * GAP;
        let height = (lines + 1) as f32 * LINE_HEIGHT + gaps + GRAPH_HEIGHT;
        let width = BARS as f32;
        let corner = Vec2::splat(12.0);
        let size = Vec2::new(width, height) + 2.0 * PADDING;
        let back = Rect::new(corner.x, corner.y, size.x, size.y);
        ui.fill(back, 6.0, theme::PANEL.with_w(0.92));

        let heading = Style::new(12.0, Weight::SemiBold, theme::TEXT);
        let label = Style::new(12.0, Weight::Regular, theme::MUTED);
        let value = Style::new(12.0, Weight::Medium, theme::TEXT);
        let Vec2 { x, mut y } = corner + PADDING;
        let middle = LINE_HEIGHT / 2.0;
        let version = concat!("rhycochet ", env!("CARGO_PKG_VERSION"));
        ui.text(version, x, y + middle, Align::Left, width, heading);
        y += LINE_HEIGHT;
        self.times.draw(ui, Rect::new(x, y, width, GRAPH_HEIGHT));
        y += GRAPH_HEIGHT;
        for group in groups {
            y += GAP;
            for (name, text) in group {
                let (left, room) = (x + VALUES_LEFT, width - VALUES_LEFT);
                ui.text(name, x, y + middle, Align::Left, VALUES_LEFT, label);
                ui.text(&text, left, y + middle, Align::Left, room, value);
                y += LINE_HEIGHT;
            }
        }
    }

    fn frames(&self) -> Vec<(&'static str, String)> {
        let seconds = (BAR * BARS as u32).as_secs();
        let worst = self.times.worst_ms();
        vec![
            ("Draw", self.draw.to_owned()),
            ("Work", self.work.to_owned()),
            ("Worst", format!("{worst:.2} ms in the last {seconds} s")),
        ]
    }

    fn display(&self) -> Vec<(&'static str, String)> {
        let size = |[width, height]: [u32; 2]| format!("{width} × {height}");
        let mut resolution = size(self.resolution);
        if self.resolution != self.window {
            resolution += &format!(" in {}", size(self.window));
        }
        let vsync = if self.graphics.vsync { "On" } else { "Off" };
        let limit = self.graphics.fps_limit;
        let samples = match self.samples {
            1 => "Off".to_owned(),
            samples => format!("{samples}x"),
        };
        vec![
            ("Resolution", resolution),
            ("VSync", vsync.to_owned()),
            (
                "FPS limit",
                limit.map_or("None".into(), |fps| fps.to_string()),
            ),
            ("MSAA", samples),
            ("GPU", self.gpu.name.clone()),
            ("Driver", self.gpu.driver.clone()),
        ]
    }

    fn map(&self) -> Vec<(&'static str, String)> {
        let Self { stage, time_ms, .. } = *self;
        let changes = stage.changes();
        // Times are those in the song, as that is what `--start` takes.
        let time = format_time(changes.song_ms(time_ms));
        let length = format_time(stage.song_length_ms());
        let (near, judged, total) = stage.note_counts(time_ms);
        let mods: Vec<_> = changes.mods.iter().map(title).collect();
        let mods = match mods.is_empty() {
            true => "None".to_owned(),
            false => mods.join(", "),
        };
        let performance = stage.performance();
        let options = performance.options;
        let playing = match &performance.replays[..] {
            [] => ("Dance", title(options.style)),
            [replay] => ("Replay", replay.player.clone()),
            replays => ("Knockout", format!("{} players", replays.len())),
        };
        let mut lines = vec![
            ("Map", self.title.to_owned()),
            ("Time", format!("{time} / {length}")),
            ("Notes", format!("{near} near, {judged} / {total} played")),
            (
                "Speed",
                format!("{}x, pitch {}x", changes.speed, changes.pitch),
            ),
            ("Mods", mods),
            playing,
        ];
        if stage.mismatch().is_some() {
            lines.push(("", "Some hits aren't on any note".to_owned()));
        }
        let mut cursor = title(options.cursor);
        cursor += &match stage.cursors(time_ms)[..] {
            [Vec2 { x, y }] => format!(" at {x:.2}, {y:.2}"),
            ref cursors => format!(", {} cursors", cursors.len()),
        };
        if options.mirror > 1 {
            cursor += &format!(", {} copies", options.mirror);
        }
        lines.push(("Cursor", cursor));
        lines
    }

    /// Not counting this view itself.
    fn drawing(&self) -> Vec<(&'static str, String)> {
        let Drawn {
            calls,
            vertices,
            dots,
        } = self.drawn;
        vec![
            ("Draw calls", calls.to_string()),
            ("Vertices", vertices.to_string()),
            ("Trail dots", dots.to_string()),
        ]
    }
}

/// Such as 1:02.345, which is negative before the song starts.
fn format_time(ms: f64) -> String {
    let ms = ms.round() as i64;
    let sign = if ms < 0 { "-" } else { "" };
    let ms = ms.unsigned_abs();
    let (minutes, seconds) = (ms / 60_000, ms / 1000 % 60);
    format!("{sign}{minutes}:{seconds:02}.{:03}", ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_exact() {
        assert_eq!(format_time(62_345.4), "1:02.345");
        assert_eq!(format_time(-1500.0), "-0:01.500");
        assert_eq!(format_time(-0.2), "0:00.000");
    }

    #[test]
    fn long_frames_stay_for_a_while() {
        let mut times = FrameTimes::new();
        let mut now = Duration::ZERO;
        let mut frame = |times: &mut FrameTimes, ms| {
            now += Duration::from_millis(ms);
            times.add(now);
        };
        // Loading isn't a frame.
        frame(&mut times, 900);
        assert_eq!(times.worst_ms(), 0.0);
        for _ in 0..100 {
            frame(&mut times, 5);
        }
        frame(&mut times, 100);
        frame(&mut times, 5);
        assert_eq!(times.worst_ms(), 100.0);
        let late = times.bars.iter().filter(|&&ms| ms == 100.0).count();
        assert!((4..=5).contains(&late), "{late} bars");

        for _ in 0..1300 {
            frame(&mut times, 5);
        }
        assert_eq!(times.worst_ms(), 5.0);
        assert_eq!(times.bars.len(), BARS);
        // Even one that is longer than the graph.
        frame(&mut times, 60_000);
        assert_eq!(times.bars.len(), BARS);
    }
}
