//! The glowing cursor and its trail.
//!
//! Based on danser-go's cursor and its default settings, copyright (c)
//! 2018-2026 Sebastian Krajewski, licensed under GPL-3.0:
//! https://github.com/Wieku/danser-go

use glam::{FloatExt, Vec2, Vec3};
use image::{Rgba, RgbaImage};

use crate::dance::{Cursor, Mover, Options, PIXELS_PER_CELL};

/// How often the cursor's path is recorded.
const STEP_MS: f64 = 1.0;
/// How quickly the trail catches up with the cursor.
const CATCH_UP_MS: f32 = 360.0;
/// In pixels, as are all distances here except for positions.
const MAX_LENGTH: f32 = 2000.0;
/// Between each of the dots that make up the trail.
const SPACING: f64 = 1.0;
/// Of the end of the trail, compared to the start.
const END_SIZE: f32 = 0.4;

/// The playfield is smaller on the screen than osu!'s is, which would make
/// the cursor smaller too.
const SIZE_SCALE: f32 = 1.24;

/// In degrees per second.
const HUE_SPEED: f64 = 8.0;
/// In degrees per pixel or millisecond.
const RAINBOW_SPEED: f64 = 0.18;
const GRADIENT: f32 = 180.0;
/// How different the colour of each cursor that shares the notes is.
const TAG_HUE: f32 = -36.0;
/// How different the colour of the outside of the trail is.
const GLOW_HUE: f32 = -36.0;

/// One of the layers of the trail.
struct Layer {
    /// Compared to the size of the cursor.
    size: f32,
    hue: f32,
    /// How much of the trail it covers.
    length: f32,
}

const LAYERS: [Layer; 2] = [
    Layer {
        size: 16.0 / 18.0,
        hue: GLOW_HUE,
        length: 1.0,
    },
    Layer {
        size: 12.0 / 18.0,
        hue: 0.0,
        length: 0.9,
    },
];

/// What decides the colour of a cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// The options do, for one of the cursors that share the notes.
    Shared(usize),
    /// It is always this one, everywhere.
    Fixed(Vec3),
}

/// Where the cursor has been, so that its trail can be drawn at any time.
pub struct Glow {
    pub options: Options,
    paint: Paint,
    start_ms: f64,
    steps: Vec<Step>,
}

struct Step {
    position: Vec2,
    /// How far the cursor has moved in total.
    distance: f64,
    /// How long the trail is.
    trail: f32,
}

pub struct Dot {
    pub position: Vec2,
    pub radius: f32,
    pub colour: Vec3,
    pub opacity: f32,
}

impl Glow {
    pub fn new(
        options: Options,
        paint: Paint,
        mover: &dyn Mover,
        start_ms: f64,
        end_ms: f64,
    ) -> Self {
        let count = ((end_ms - start_ms).max(0.0) / STEP_MS).ceil() as usize + 1;
        let mut steps: Vec<Step> = Vec::with_capacity(count);
        for i in 0..count {
            let position = mover.position(start_ms + i as f64 * STEP_MS);
            let (distance, trail) = match steps.last() {
                Some(last) => {
                    let moved = position.distance(last.position) * PIXELS_PER_CELL;
                    // The longer the trail is, the faster it shortens.
                    let shortened = (last.trail + 3.0) * STEP_MS as f32 / CATCH_UP_MS;
                    let trail = last.trail + moved - shortened / options.length;
                    (last.distance + f64::from(moved), trail)
                }
                None => (0.0, 0.0),
            };
            steps.push(Step {
                position,
                distance,
                trail: trail.clamp(0.0, MAX_LENGTH),
            });
        }
        Self {
            options,
            paint,
            start_ms,
            steps,
        }
    }

    /// The colour of the cursor itself. `copy` is which of its mirror images it
    /// is for.
    pub fn colour(&self, time_ms: f64, copy: usize) -> Vec3 {
        let now = self.now(time_ms);
        self.colour_of(self.hue(time_ms, time_ms, now.distance, 1.0) + self.hue_of(copy))
    }

    pub fn radius(&self) -> f32 {
        self.options.size * SIZE_SCALE / PIXELS_PER_CELL
    }

    /// Calls `add` with everything the trail is made of, from back to front.
    /// There can be thousands in every frame, so they aren't collected.
    pub fn dots(&self, time_ms: f64, copy: usize, mut add: impl FnMut(Dot)) {
        let hue_of_copy = self.hue_of(copy);
        let now = self.now(time_ms);
        if f64::from(now.trail) < SPACING {
            return;
        }
        let oldest = now.distance - f64::from(now.trail);
        // Dots stay where they are, rather than following the cursor.
        let first = (oldest / SPACING).ceil() as i64;
        let last = (now.distance / SPACING).floor() as i64;
        let mut next = self.steps.partition_point(|s| s.distance <= oldest).max(1);

        let mut places = Vec::with_capacity((last - first + 1).max(0) as usize);
        for i in first..=last {
            let distance = i as f64 * SPACING;
            while next < self.steps.len() - 1 && self.steps[next].distance < distance {
                next += 1;
            }
            let Some([before, after]) = self.steps.get(next - 1..=next) else {
                break;
            };
            let between = after.distance - before.distance;
            let part = if between > 0.0 {
                ((distance - before.distance) / between).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let then_ms = self.start_ms + ((next - 1) as f64 + part) * STEP_MS;
            // From 0 for the end of the trail to 1 for the start.
            let along = ((distance - oldest) / f64::from(now.trail.max(1.0))) as f32;
            places.push((
                before.position.lerp(after.position, part as f32),
                self.hue(time_ms, then_ms, distance, along) + hue_of_copy,
                along,
            ));
        }

        for layer in &LAYERS {
            let end = 1.0 - layer.length;
            let radius = self.radius() * layer.size;
            for &(position, hue, along) in &places {
                add(Dot {
                    position,
                    radius: radius * END_SIZE.lerp(1.0, smoothstep(end, 1.0, along)),
                    colour: self.colour_of(hue + layer.hue),
                    opacity: smoothstep(end, 1.0 - layer.length * 2.0 / 3.0, along),
                });
            }
        }
    }

    /// In between the recorded steps.
    fn now(&self, time_ms: f64) -> Step {
        let steps = (time_ms - self.start_ms) / STEP_MS;
        let steps = steps.clamp(0.0, (self.steps.len() - 1) as f64);
        let before = &self.steps[steps as usize];
        let after = &self.steps[(steps as usize + 1).min(self.steps.len() - 1)];
        let part = steps.fract();
        Step {
            position: before.position.lerp(after.position, part as f32),
            distance: before.distance.lerp(after.distance, part),
            trail: before.trail.lerp(after.trail, part as f32),
        }
    }

    /// How much a cursor's hue differs from the first one's. They are spread
    /// evenly over the mirror images.
    fn hue_of(&self, copy: usize) -> f32 {
        let part = copy as f32 / self.options.mirror.max(1) as f32;
        let index = match self.paint {
            Paint::Shared(index) => index,
            Paint::Fixed(_) => 0,
        };
        index as f32 * TAG_HUE + part * 360.0
    }

    fn colour_of(&self, hue: f32) -> Vec3 {
        match self.paint {
            Paint::Shared(_) => colour(hue),
            Paint::Fixed(colour) => colour,
        }
    }

    /// The hue, in degrees, of where the cursor was `then_ms`.
    fn hue(&self, time_ms: f64, then_ms: f64, distance: f64, along: f32) -> f32 {
        let base = time_ms.max(0.0) / 1000.0 * HUE_SPEED;
        let hue = base
            + match self.options.cursor {
                Cursor::Solid | Cursor::Rhythia => 0.0,
                Cursor::Rainbow => distance * RAINBOW_SPEED,
                Cursor::Cycle => then_ms * RAINBOW_SPEED,
                Cursor::Gradient => f64::from(GRADIENT * (1.0 - along)),
            };
        // Like `rem_euclid`, which is slow enough to matter for this many dots.
        let turns = (hue / 360.0) as i64 as f64;
        let hue = (hue - turns * 360.0) as f32;
        if hue < 0.0 { hue + 360.0 } else { hue }
    }
}

/// The brightest colour of a hue, which is in degrees.
pub fn colour(hue: f32) -> Vec3 {
    let hue = hue / 60.0;
    let channel = |offset: f32| {
        // This is also instead of `rem_euclid`.
        let hue = hue + offset;
        let hue = hue - (hue / 6.0) as i32 as f32 * 6.0;
        let hue = if hue < 0.0 { hue + 6.0 } else { hue };
        ((hue - 3.0).abs() - 1.0).clamp(0.0, 1.0)
    };
    Vec3::new(channel(0.0), channel(4.0), channel(2.0))
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// Images are drawn here to have the same shapes as the original's, which aren't
// under its licence.

pub fn trail_image() -> RgbaImage {
    round_image(|radius| 0.9 * (1.0 - (radius / 0.88).powf(1.8)))
}

/// The coloured part of the cursor, which glows.
pub fn cursor_image() -> RgbaImage {
    round_image(|radius| {
        let glow = 2.44 * (1.0 - radius) * (1.0 - radius);
        glow.lerp(1.0, 1.0 - smoothstep(0.46, 0.52, radius))
    })
}

/// The white middle of the cursor.
pub fn cursor_top_image() -> RgbaImage {
    round_image(|radius| 1.0 - smoothstep(0.35, 0.53, radius))
}

/// `opacity` depends on the distance from the middle, which is up to 1 at the
/// edges.
fn round_image(opacity: impl Fn(f32) -> f32) -> RgbaImage {
    const SIZE: u32 = 128;
    RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let position = (Vec2::new(x as f32, y as f32) + 0.5) / SIZE as f32 * 2.0 - 1.0;
        let radius = position.length();
        let opacity = if radius < 1.0 { opacity(radius) } else { 0.0 };
        Rgba([
            255,
            255,
            255,
            (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moves right by 1 every 100 ms, then stops.
    struct Moving;

    impl Mover for Moving {
        fn position(&self, time_ms: f64) -> Vec2 {
            Vec2::new(time_ms.min(5000.0) as f32 / 100.0, 0.0)
        }
    }

    fn glow(cursor: Cursor) -> Glow {
        let options = Options {
            cursor,
            ..Options::default()
        };
        Glow::new(options, Paint::Shared(0), &Moving, 0.0, 10_000.0)
    }

    fn dots(glow: &Glow, time_ms: f64, copy: usize) -> Vec<Dot> {
        let mut dots = Vec::new();
        glow.dots(time_ms, copy, |dot| dots.push(dot));
        dots
    }

    #[test]
    fn trail_follows_the_cursor_and_then_catches_up() {
        let glow = glow(Cursor::Solid);
        let dots_at = |time_ms| dots(&glow, time_ms, 0);
        let dots = dots_at(4000.0);
        // It settles on how far the cursor moves in the time to catch up.
        let expected = 1.28 * CATCH_UP_MS * 2.0;
        assert!(
            (dots.len() as f32 - expected).abs() < 10.0,
            "{}",
            dots.len()
        );

        // Both layers go from the end to the cursor, growing and getting less
        // transparent.
        for layer in dots.chunks(dots.len() / 2) {
            let (first, last) = (&layer[0], &layer[layer.len() - 1]);
            assert!((last.position.x - 40.0).abs() < 0.02);
            assert!((first.position.x - 36.4).abs() < 0.05);
            assert!(first.opacity < 0.01 && last.opacity == 1.0);
            assert!(first.radius < last.radius);
        }
        assert!(dots_at(5500.0).len() < dots.len() / 2);
        assert!(dots_at(9000.0).is_empty());
        assert!(dots_at(-100.0).is_empty() && dots_at(1e6).is_empty());
    }

    #[test]
    fn colours() {
        assert_eq!(colour(0.0), Vec3::X);
        assert_eq!(colour(120.0), Vec3::Y);
        assert_eq!(colour(-120.0), Vec3::Z);
        assert_eq!(colour(60.0), Vec3::new(1.0, 1.0, 0.0));
        for hue in [-1.0, 359.0, 719.0] {
            assert!(colour(hue).abs_diff_eq(colour(359.0), 1e-4));
        }

        let hues = |cursor| {
            let mut colours: Vec<_> = dots(&glow(cursor), 4000.0, 0)
                .iter()
                .map(|d| d.colour)
                .collect();
            colours.truncate(colours.len() / 2);
            colours.dedup();
            colours.len()
        };
        assert_eq!(hues(Cursor::Solid), 1);
        for cursor in [Cursor::Rainbow, Cursor::Cycle, Cursor::Gradient] {
            assert!(hues(cursor) > 100);
        }
    }

    #[test]
    fn every_cursor_has_its_own_colour() {
        let options = Options {
            tag: 2,
            mirror: 3,
            ..Options::default()
        };
        let [first, second] =
            [0, 1].map(|i| Glow::new(options, Paint::Shared(i), &Moving, 0.0, 5000.0));
        assert_eq!(first.colour(0.0, 0), Vec3::X);
        assert!(first.colour(0.0, 1).abs_diff_eq(Vec3::Y, 1e-3));
        assert!(first.colour(0.0, 2).abs_diff_eq(Vec3::Z, 1e-3));
        assert!(second.colour(0.0, 0).abs_diff_eq(colour(-36.0), 1e-3));
        let dot = |copy| dots(&first, 4000.0, copy).last().unwrap().colour;
        assert!(dot(1).abs_diff_eq(first.colour(4000.0, 1), 1e-2));
        assert_ne!(dot(0), dot(1));

        let fixed = Glow::new(options, Paint::Fixed(Vec3::Y), &Moving, 0.0, 5000.0);
        for (time_ms, copy) in [(0.0, 0), (4000.0, 1)] {
            assert_eq!(fixed.colour(time_ms, copy), Vec3::Y);
            let dots = dots(&fixed, time_ms, copy);
            assert!(dots.iter().all(|dot| dot.colour == Vec3::Y));
        }
    }

    #[test]
    fn rainbow_stays_where_it_was_left() {
        let glow = glow(Cursor::Rainbow);
        let at = |time_ms: f64| {
            let dots = dots(&glow, time_ms, 0);
            let dot = dots.iter().find(|d| (d.position.x - 38.0).abs() < 0.004);
            dot.unwrap().colour
        };
        // Other than changing slowly with everything else.
        assert!(at(3900.0).abs_diff_eq(at(3910.0), 0.01));
    }
}
