//! What a moment of a map looks like. The camera is at the origin, looking
//! along -Z, with +Y up. What is in play is on a plane facing it.

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec4};

use super::glow::{Glow, Paint};
use super::players::{self, add_list, add_out, cursor_scale, presence};
use super::text::{Alignment, Typesetter};
use crate::changes::{Changes, Mod};
use crate::dance::{self, Mover, START_MS};
use crate::game::{Profile, Rays, Trail};
use crate::judge::{Grade, Results, Tally};
use crate::knockout::{Player, Rule, knock_out};
use crate::map::Note;
use crate::replay::Replay;

/// How far the camera is from where notes are hit.
const CAMERA_DISTANCE: f32 = 3.311;
/// Notes come slightly faster than the approach rate says.
const SPEED_SCALE: f32 = 1.01;
const BORDER_SIZE: f32 = 2.8385;
/// For a cursor with a scale of 1, including the space around it in its image.
const CURSOR_SIZE: f32 = 0.2551;

// Panels are attached to the edges of the border. Sizes of text are the width
// and height of an em, as the game doesn't keep its proportions.
const LABEL_SIZE: Vec2 = Vec2::new(0.0930, 0.0899);
const LABEL_OPACITY: f32 = 160.0 / 255.0;
const VALUE_SIZE: Vec2 = Vec2::new(0.1040, 0.0996);
const TITLE_SIZE: Vec2 = Vec2::new(0.0954, 0.1034);
const TIME_SIZE: Vec2 = Vec2::new(0.0940, 0.1037);
const TIME_OPACITY: f32 = 190.0 / 255.0;
/// How far the middles of the side panels are from the border.
const SIDE_CENTRE: f32 = 0.4252;
const EMPTY_BAR_OPACITY: f32 = 40.0 / 255.0;

/// How long there is something to show for once every note has gone.
const AFTER_LAST_NOTE_MS: f64 = 1000.0;

/// Background rays are lines that fly past the camera, over and over.
const RAY_LOOP_MS: f64 = 4200.0;
const RAY_DISTANCE: f32 = 7.0;
const RAY_LENGTH: f32 = 1.0;
const RAY_OPACITY_SCALE: f32 = 0.39;
const RAYS_PER_INTENSITY: f32 = 85.0;

/// Text is this many times larger in the atlas than on the screen.
const TEXT_SUPERSAMPLING: f32 = 2.0;

/// How a map is played.
#[derive(Clone, Default)]
pub struct Performance {
    pub options: dance::Options,
    /// If there are replays then all but which part to show has to be from
    /// [`Replay::shared_changes`].
    pub changes: Changes,
    /// To follow instead of dancing. More than one is a knockout.
    pub replays: Vec<Arc<Replay>>,
    pub rule: Rule,
}

/// Everything about a map and the player's settings that affects how it looks.
pub struct Stage {
    /// When and where they are played, but closer together than they should be
    /// if the grid is larger.
    notes: Vec<Note>,
    /// How many notes there were before the first of these.
    skipped: usize,
    note_colours: Vec<Vec3>,
    title: String,
    /// Before any changes.
    song_length_ms: f64,
    profile: Profile,
    /// Those that share the notes, or one for each replay.
    cursors: Vec<Dancer>,
    performance: Performance,
    /// In a knockout this is for any of the players.
    results: Results,
    /// Each has a cursor. There are none unless it is a knockout.
    players: Vec<Player>,
    mismatch: Option<String>,
    /// Whether to show what is around the playfield.
    pub show_hud: bool,
    length_ms: f64,
}

/// One of the cursors.
struct Dancer {
    path: Box<dyn Mover>,
    /// `None` for the game's own cursor.
    glow: Option<Glow>,
}

/// The textures that can be drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Image {
    /// A plain colour, optionally with rounded corners.
    None,
    Glyphs,
    Note,
    Border,
    Cursor,
    Trail,
    GlowTrail,
    GlowCursor,
    GlowCursorTop,
    Grade(Grade),
    Background(usize),
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    /// sRGB.
    pub colour: [f32; 4],
    /// For [`Image::None`], the width, height and corner radius.
    pub rounding: [f32; 3],
}

/// Consecutive triangles with the same image.
pub struct Draw {
    pub image: Image,
    pub vertices: Range<u32>,
}

/// What to draw, from back to front.
#[derive(Default)]
pub struct Frame {
    pub vertices: Vec<Vertex>,
    pub draws: Vec<Draw>,
    /// Cursors that glow and so get brighter where they overlap each other, on
    /// top of everything else. Each is drawn by itself first.
    pub glowing: Vec<Vec<Draw>>,
    /// On top of even those.
    pub over: Vec<Draw>,
}

/// The size of what is being drawn to.
#[derive(Clone, Copy)]
pub struct View {
    pub width: f32,
    pub height: f32,
}

/// A flat surface in the world.
#[derive(Clone, Copy)]
pub(super) struct Plane {
    origin: Vec3,
    right: Vec3,
    up: Vec3,
}

impl Plane {
    pub(super) fn point(&self, position: Vec2) -> Vec3 {
        self.origin + self.right * position.x + self.up * position.y
    }

    /// The same plane turned around its middle.
    fn turned(&self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            right: self.right * cos + self.up * sin,
            up: self.up * cos - self.right * sin,
            ..*self
        }
    }

    /// The same plane further from the camera.
    fn behind(mut self, distance: f32) -> Self {
        self.origin.z -= distance;
        self
    }
}

/// Puts text on planes that are as far away as the playfield. Sizes are the
/// width and height of an em.
pub(super) struct Writer<'a> {
    typesetter: &'a mut Typesetter,
    pixels_per_unit: f32,
}

impl Writer<'_> {
    /// `align` is which part of the text is at `position`: 0 for the left, 0.5
    /// for the middle or 1 for the right.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn text(
        &mut self,
        frame: &mut Frame,
        plane: &Plane,
        text: &str,
        position: Vec2,
        align: f32,
        size: Vec2,
        colour: Vec4,
    ) {
        let pixels = size.max_element() * self.pixels_per_unit * TEXT_SUPERSAMPLING;
        let pixels = pixels.round().clamp(1.0, 512.0) as u32;
        let (glyphs, width) = self.typesetter.lay_out(text, 0, pixels, Alignment::Free);
        let start = position - Vec2::X * width * align * size;
        for glyph in glyphs {
            let min = start + glyph.position * size;
            let max = min + glyph.size * size;
            frame.quad(Image::Glyphs, plane, min, max, glyph.uv, colour);
        }
    }

    /// In ems.
    pub(super) fn width(&mut self, text: &str) -> f32 {
        self.typesetter.width(text, 0)
    }
}

impl Frame {
    /// `uv` is that of the top left and bottom right corners.
    fn quad(
        &mut self,
        image: Image,
        plane: &Plane,
        min: Vec2,
        max: Vec2,
        uv: [Vec2; 2],
        colour: Vec4,
    ) {
        let [a, b] = uv;
        let corners = [
            (min, Vec2::new(a.x, b.y)),
            (max.with_y(min.y), b),
            (max, Vec2::new(b.x, a.y)),
            (min.with_y(max.y), a),
        ];
        self.polygon(
            image,
            corners.map(|(position, uv)| (plane.point(position), uv)),
            colour,
            Vec3::ZERO,
        );
    }

    pub(super) fn polygon(
        &mut self,
        image: Image,
        corners: [(Vec3, Vec2); 4],
        colour: Vec4,
        rounding: Vec3,
    ) {
        if colour.w <= 0.0 {
            return;
        }
        let start = self.vertices.len() as u32;
        self.vertices
            .extend([0, 1, 2, 0, 2, 3].map(|i: usize| Vertex {
                position: corners[i].0.into(),
                uv: corners[i].1.into(),
                colour: colour.into(),
                rounding: rounding.into(),
            }));
        let end = self.vertices.len() as u32;
        match self.draws.last_mut() {
            Some(draw) if draw.image == image => draw.vertices.end = end,
            _ => self.draws.push(Draw {
                image,
                vertices: start..end,
            }),
        }
    }

    /// Draws a whole image, centred on a point.
    pub(super) fn image(
        &mut self,
        image: Image,
        plane: &Plane,
        centre: Vec2,
        size: Vec2,
        colour: Vec4,
    ) {
        let (min, max) = (centre - size / 2.0, centre + size / 2.0);
        self.quad(image, plane, min, max, [Vec2::ZERO, Vec2::ONE], colour);
    }

    /// Draws a rounded bar, or only the left part of one.
    fn bar(&mut self, plane: &Plane, shape: &BarShape, filled: f32, colour: Vec4) {
        let size = Vec2::new(shape.width, shape.top - shape.bottom);
        let left = -size.x / 2.0;
        let corners = [
            (0.0, shape.bottom, 1.0),
            (filled, shape.bottom, 1.0),
            (filled, shape.top, 0.0),
            (0.0, shape.top, 0.0),
        ]
        .map(|(u, y, v)| {
            (
                plane.point(Vec2::new(left + size.x * u, y)),
                Vec2::new(u, v),
            )
        });
        self.polygon(Image::None, corners, colour, size.extend(shape.radius));
    }
}

/// `top` and `bottom` are distances from the edge that a panel is attached to.
struct BarShape {
    width: f32,
    top: f32,
    bottom: f32,
    radius: f32,
}

const PROGRESS_BAR: BarShape = BarShape {
    width: 2.656,
    top: 0.1027,
    bottom: 0.0664,
    radius: 0.010,
};
const HEALTH_BAR: BarShape = BarShape {
    width: 2.668,
    top: -0.0976,
    bottom: -0.1473,
    radius: 0.013,
};

/// Works out how everyone in the replays does, and says if any of them don't
/// seem to be for this version of the map, which is when some of their hits
/// aren't on any note.
fn watch(performance: &Performance, notes: &[Note]) -> (Vec<Player>, Option<String>) {
    let changes = &performance.changes;
    let replays = &performance.replays;
    let mut unmatched = Vec::new();
    let players = replays.iter().map(|replay| {
        let name = replay.player.clone();
        let (results, hits) = replay.results(notes, changes);
        if hits > 0 && !unmatched.contains(&name) {
            unmatched.push(name.clone());
        }
        // The miss that makes them fail can be just after their last frame.
        let end_ms = changes.played_ms(replay.end_ms().into());
        let end_ms = results.end_ms().map_or(end_ms, |ms| ms.max(end_ms));
        Player {
            name,
            mods: replay.mods,
            speed: replay.speed,
            results,
            failed_ms: replay.failed_ms.map(|_| end_ms),
            out_ms: None,
        }
    });
    let mut players: Vec<_> = players.collect();
    knock_out(&mut players, performance.rule);
    let mismatch = (!unmatched.is_empty()).then(|| {
        let names = unmatched.join(", ");
        format!("Some hits by {names} aren't on any note, so the map may have changed since then")
    });
    (players, mismatch)
}

impl Stage {
    /// `notes` and `song_length_ms` are from before any changes.
    pub fn new(
        notes: &[Note],
        title: String,
        song_length_ms: f64,
        profile: Profile,
        note_colours: Vec<Vec3>,
        performance: Performance,
    ) -> Self {
        let changes = performance.changes;
        let last_note_ms = |notes: &[Note]| notes.last().map_or(0.0, |n| f64::from(n.time_ms));
        let song_length_ms = song_length_ms.max(last_note_ms(notes));
        let (players, mismatch) = watch(&performance, notes);
        let (notes, skipped) = changes.notes(notes);
        let after_last_ms = last_note_ms(&notes) + AFTER_LAST_NOTE_MS;
        let mut length_ms = changes.played_ms(song_length_ms).max(after_last_ms);
        if let Some(end_ms) = changes.end_ms {
            length_ms = length_ms.min(changes.played_ms(end_ms.into()));
        }
        // There is nothing more to see once everybody has failed.
        let outs: Option<Vec<_>> = players.iter().map(|player| player.out_ms).collect();
        if let Some(last_ms) = outs.and_then(|outs| outs.into_iter().reduce(f64::max)) {
            length_ms = length_ms.min(last_ms.max(0.0) + AFTER_LAST_NOTE_MS);
        }
        let mut stage = Self {
            notes,
            skipped,
            note_colours,
            title,
            song_length_ms,
            profile,
            cursors: Vec::new(),
            performance,
            results: Results::new(Vec::new()),
            players,
            mismatch,
            show_hud: true,
            length_ms,
        };
        if let [player] = &mut stage.players[..] {
            stage.results = std::mem::replace(&mut player.results, Results::new(Vec::new()));
            stage.players.clear();
        } else if !stage.players.is_empty() {
            let players = stage.players.iter();
            let players: Vec<_> = players
                .map(|player| (&player.results, player.out_ms.unwrap_or(f64::INFINITY)))
                .collect();
            stage.results = Results::of_anyone(&players);
        }
        stage.plan();
        stage
    }

    pub fn set_options(&mut self, options: dance::Options) {
        let previous = std::mem::replace(&mut self.performance.options, options);
        let glows = |options: dance::Options| options.cursor != dance::Cursor::Rhythia;
        let is_dance = self.performance.replays.is_empty();
        if is_dance && (options.style, options.tag) != (previous.style, previous.tag) {
            self.plan();
        } else if options.length != previous.length || glows(options) != glows(previous) {
            self.set_glow();
        } else {
            // The rest doesn't change where the trail is.
            for glow in self.cursors.iter_mut().filter_map(|c| c.glow.as_mut()) {
                glow.options = options;
            }
        }
    }

    fn plan(&mut self) {
        let Performance {
            options, changes, ..
        } = &self.performance;
        let paths: Vec<Box<dyn Mover>> = if self.performance.replays.is_empty() {
            let tag = options.tag.max(1);
            let paths = options.style.plan(&self.notes, self.length_ms, tag);
            let movers: Vec<_> = paths.iter().map(|path| path as &dyn Mover).collect();
            self.results = Results::of_dance(&self.notes, &movers);
            let paths = paths.into_iter().map(|path| Box::new(path) as Box<_>);
            paths.collect()
        } else {
            let replays = self.performance.replays.iter();
            let tracks = replays.map(|replay| Box::new(replay.track(changes)) as Box<_>);
            tracks.collect()
        };
        let cursors = paths.into_iter().map(|path| Dancer { path, glow: None });
        self.cursors = cursors.collect();
        self.set_glow();
    }

    fn set_glow(&mut self) {
        let (options, end_ms) = (self.performance.options, self.length_ms);
        if options.cursor == dance::Cursor::Rhythia {
            for cursor in &mut self.cursors {
                cursor.glow = None;
            }
            return;
        }
        // Long maps take a while, so they are done at the same time.
        let paint = |i| match self.players.is_empty() {
            true => Paint::Shared(i),
            false => Paint::Fixed(players::colour(i, self.players.len())),
        };
        let paints: Vec<_> = (0..self.cursors.len()).map(paint).collect();
        std::thread::scope(|scope| {
            for (cursor, paint) in self.cursors.iter_mut().zip(paints) {
                scope.spawn(move || {
                    cursor.glow = Some(Glow::new(options, paint, &*cursor.path, START_MS, end_ms));
                });
            }
        });
    }

    pub fn changes(&self) -> Changes {
        self.performance.changes
    }

    /// Says if any replay doesn't seem to be for this version of the map.
    pub fn mismatch(&self) -> Option<&str> {
        self.mismatch.as_deref()
    }

    pub fn players(&self) -> &[Player] {
        &self.players
    }

    /// How the whole of it went, or will go.
    pub fn result(&self) -> Tally {
        self.results.at(f64::INFINITY)
    }

    /// How long the song is, from before any changes.
    pub fn song_length_ms(&self) -> f64 {
        self.song_length_ms
    }

    /// When the first note is played.
    pub fn first_note_ms(&self) -> f64 {
        self.notes.first().map_or(0.0, |n| f64::from(n.time_ms))
    }

    /// When there is nothing left to show.
    pub fn length_ms(&self) -> f64 {
        self.length_ms
    }

    pub fn vertical_fov(&self) -> f32 {
        self.profile.camera_fov
    }

    pub fn background_colour(&self) -> Vec3 {
        self.profile.background_colour
    }

    /// `image_sizes` are those of the background images.
    pub fn frame(
        &self,
        typesetter: &mut Typesetter,
        view: View,
        image_sizes: &[Vec2],
        time_ms: f64,
    ) -> Frame {
        let mut frame = Frame::default();
        let profile = &self.profile;
        self.add_backgrounds(&mut frame, view, image_sizes);
        if let Some(rays) = &profile.rays {
            add_rays(&mut frame, rays, time_ms);
        }

        // With more than one cursor it follows the middle of them all, which
        // for mirror images is always that of the grid.
        let presences: Vec<_> = match &self.players[..] {
            [] => vec![1.0; self.cursors.len()],
            players => players.iter().map(|p| presence(p, time_ms)).collect(),
        };
        let positions = self.cursors.iter().zip(&presences);
        let positions = positions.map(|(c, presence)| c.path.position(time_ms) * presence);
        let total = presences.iter().sum::<f32>();
        let middle = positions.sum::<Vec2>() / total.max(1e-3);
        let mirror = self.performance.options.mirror.max(1);
        let middle = if mirror > 1 { Vec2::ZERO } else { middle };
        let camera = middle * profile.parallax;
        let playfield = Plane {
            origin: (-camera).extend(-CAMERA_DISTANCE),
            right: Vec3::X,
            up: Vec3::Y,
        };
        frame.image(
            Image::Border,
            &playfield,
            Vec2::ZERO,
            Vec2::splat(BORDER_SIZE),
            profile.border_colour.extend(profile.border_opacity),
        );
        let pixels_per_unit =
            view.height / 2.0 / (profile.camera_fov / 2.0).tan() / CAMERA_DISTANCE;
        let mut writer = Writer {
            typesetter,
            pixels_per_unit,
        };
        if self.show_hud {
            self.add_panels(&mut frame, &mut writer, &playfield, time_ms);
        }
        let copies: Vec<_> = (0..mirror)
            .map(|i| playfield.turned(i as f32 / mirror as f32 * TAU))
            .collect();
        self.add_notes(&mut frame, &copies, time_ms);

        let thickness = match self.players.is_empty() {
            true => 1.0,
            false => cursor_scale(presences.iter().sum(), self.players.len()),
        };
        let is_alone = copies.len() * self.cursors.len() == 1;
        for (i, playfield) in copies.iter().enumerate() {
            for (which, (cursor, &presence)) in self.cursors.iter().zip(&presences).enumerate() {
                if presence <= 0.0 {
                    continue;
                }
                let scale = presence * thickness;
                let position = cursor.path.position(time_ms);
                let Some(glow) = &cursor.glow else {
                    let count = self.players.len();
                    let colour = (count > 0).then(|| players::colour(which, count));
                    let path = &*cursor.path;
                    self.add_cursor(&mut frame, playfield, path, time_ms, scale, colour);
                    continue;
                };
                let before = (!is_alone).then(|| std::mem::take(&mut frame.draws));
                add_glow(&mut frame, playfield, glow, position, time_ms, i, scale);
                if let Some(before) = before {
                    let draws = std::mem::replace(&mut frame.draws, before);
                    frame.glowing.push(draws);
                }
            }
        }
        if self.show_hud && !self.players.is_empty() {
            self.add_players(&mut frame, typesetter, view, &playfield, time_ms);
        }
        frame
    }

    /// Adds how everyone in a knockout is doing.
    fn add_players(
        &self,
        frame: &mut Frame,
        typesetter: &mut Typesetter,
        view: View,
        playfield: &Plane,
        time_ms: f64,
    ) {
        // It doesn't move with the camera, and is as big for any field of view.
        let half_height = players::SCREEN_HEIGHT / 2.0;
        let screen = Plane {
            origin: Vec3::NEG_Z * (half_height / (self.profile.camera_fov / 2.0).tan()),
            right: Vec3::X,
            up: Vec3::Y,
        };
        let mut writer = Writer {
            typesetter,
            pixels_per_unit: view.height / players::SCREEN_HEIGHT,
        };
        let before = std::mem::take(&mut frame.draws);
        for (i, (player, cursor)) in self.players.iter().zip(&self.cursors).enumerate() {
            if let Some(out_ms) = player.out_ms {
                let position = cursor.path.position(out_ms);
                let colour = players::colour(i, self.players.len());
                add_out(
                    frame,
                    &mut writer,
                    playfield,
                    player,
                    position,
                    colour,
                    time_ms,
                );
            }
        }
        let half_width = half_height * view.width / view.height;
        let players = &self.players;
        add_list(frame, &mut writer, &screen, half_width, players, time_ms);
        frame.over = std::mem::replace(&mut frame.draws, before);
    }

    /// Draws the game's own cursor, in another colour if there is one.
    fn add_cursor(
        &self,
        frame: &mut Frame,
        playfield: &Plane,
        path: &dyn Mover,
        time_ms: f64,
        scale: f32,
        colour: Option<Vec3>,
    ) {
        let cursor = path.position(time_ms);
        let profile = &self.profile;
        let size = Vec2::splat(CURSOR_SIZE * profile.cursor.scale * scale);
        if let Some(trail) = &profile.trail {
            for stamp in trail_stamps(trail, size.x, path, time_ms) {
                let colour = colour.unwrap_or(trail.colour).extend(stamp.opacity);
                let size = size * stamp.scale;
                frame.image(Image::Trail, playfield, stamp.position, size, colour);
            }
        }
        let colour = colour.unwrap_or(profile.cursor.colour);
        let colour = colour.extend(profile.cursor.opacity);
        frame.image(Image::Cursor, playfield, cursor, size, colour);
    }

    /// Background images cover the whole screen, and don't move.
    fn add_backgrounds(&self, frame: &mut Frame, view: View, image_sizes: &[Vec2]) {
        let half_height = (self.profile.camera_fov / 2.0).tan();
        let screen = Vec2::new(half_height * view.width / view.height, half_height) * 2.0;
        let plane = Plane {
            origin: Vec3::NEG_Z,
            right: Vec3::X,
            up: Vec3::Y,
        };
        let images = self.profile.background_images.iter().zip(image_sizes);
        for (i, (image, &size)) in images.enumerate() {
            let size = size * (screen / size).max_element();
            let colour = image.tint.extend(image.opacity);
            frame.image(Image::Background(i), &plane, Vec2::ZERO, size, colour);
        }
    }

    /// `copies` are where to repeat them.
    fn add_notes(&self, frame: &mut Frame, copies: &[Plane], time_ms: f64) {
        let profile = &self.profile;
        let approach_ms = profile.spawn_distance / profile.approach_rate * 1000.0;
        let speed = profile.approach_rate * SPEED_SCALE / 1000.0;
        let mods = self.performance.changes.mods;
        let vanishes = if mods.has(Mod::Ghost) {
            Some(GHOST)
        } else if mods.has(Mod::HalfGhost) || profile.half_ghost {
            Some(HALF_GHOST)
        } else {
            None
        };
        let start = self
            .notes
            .partition_point(|n| f64::from(n.time_ms) <= time_ms - Results::LONGEST_LEFT_MS);
        let end = self
            .notes
            .partition_point(|n| f64::from(n.time_ms) < time_ms + f64::from(approach_ms));
        for (i, note) in (start..end).zip(&self.notes[start..end]).rev() {
            if !self.results.is_left(i, time_ms) {
                continue;
            }
            let time_left = (f64::from(note.time_ms) - time_ms) as f32;
            let fade_ms = (approach_ms * profile.fade_length).max(1e-3);
            let mut opacity = ((approach_ms - time_left) / fade_ms).min(1.0);
            if let Some(vanish) = &vanishes {
                opacity = opacity.min(vanish.opacity(time_left));
            }
            let index = self.skipped + i;
            let mut position = note.position;
            if mods.has(Mod::Chaos) {
                position += chaos(index, time_left * self.performance.changes.speed);
            }
            let colour = self.note_colours[index % self.note_colours.len()]
                .extend(opacity * profile.note_opacity);
            // In the middle they would all be in the same place.
            let is_middle = position.abs_diff_eq(Vec2::ZERO, 1e-3);
            for playfield in &copies[..if is_middle { 1 } else { copies.len() }] {
                let plane = playfield.behind(speed * time_left);
                let size = Vec2::splat(profile.note_scale);
                frame.image(Image::Note, &plane, position, size, colour);
            }
        }
    }

    /// Adds everything around the playfield. Panels tilt towards the camera.
    fn add_panels(&self, frame: &mut Frame, writer: &mut Writer, playfield: &Plane, time_ms: f64) {
        let profile = &self.profile;
        let (sin, cos) = profile.panel_angle.sin_cos();
        let edge = |direction: Vec2| Plane {
            origin: playfield.point(direction * BORDER_SIZE / 2.0),
            ..*playfield
        };
        let top = Plane {
            up: Vec3::new(0.0, cos, sin),
            ..edge(Vec2::Y)
        };
        let bottom = Plane {
            up: Vec3::new(0.0, cos, -sin),
            ..edge(Vec2::NEG_Y)
        };
        let left = Plane {
            right: Vec3::new(cos, 0.0, -sin),
            ..edge(Vec2::NEG_X)
        };
        let right = Plane {
            right: Vec3::new(cos, 0.0, sin),
            ..edge(Vec2::X)
        };

        let text_colour = |opacity| profile.text_colour.extend(opacity);
        let mut text = |frame: &mut Frame, plane: &Plane, text: &str, position, size, opacity| {
            writer.text(
                frame,
                plane,
                text,
                position,
                0.5,
                size,
                text_colour(opacity),
            );
        };

        let tally = self.results.at(time_ms);
        let song_ms = self.performance.changes.song_ms(time_ms);
        let elapsed_ms = song_ms.clamp(0.0, self.song_length_ms);
        if profile.song_info {
            let title = Vec2::new(0.0, 0.3411);
            text(frame, &top, &self.title, title, TITLE_SIZE, 1.0);
            let times = [elapsed_ms, self.song_length_ms]
                .map(format_time)
                .join(" / ");
            let position = Vec2::new(0.0, 0.1703);
            text(frame, &top, &times, position, TIME_SIZE, TIME_OPACITY);
        }
        if let Some(bar) = profile.progress_bar {
            frame.bar(
                &top,
                &PROGRESS_BAR,
                1.0,
                Vec3::ONE.extend(EMPTY_BAR_OPACITY),
            );
            let progress = (elapsed_ms / self.song_length_ms.max(1.0)) as f32;
            frame.bar(
                &top,
                &PROGRESS_BAR,
                progress,
                bar.colour.extend(bar.opacity),
            );
        }
        // Knockouts have a list of how everyone is doing instead.
        if !self.players.is_empty() {
            return;
        }
        if let Some(bar) = profile.health_bar {
            if tally.health < 1.0 {
                let empty = Vec3::ONE.extend(EMPTY_BAR_OPACITY);
                frame.bar(&bottom, &HEALTH_BAR, 1.0, empty);
            }
            let colour = bar.colour.extend(bar.opacity);
            frame.bar(&bottom, &HEALTH_BAR, tally.health, colour);
        }

        let opacity = profile.panel_opacity;
        let mut entry = |plane: &Plane, x, heights: [f32; 2], label: &str, value: &str| {
            let [label_y, value_y] = heights.map(|y| Vec2::new(x, y));
            text(
                frame,
                plane,
                label,
                label_y,
                LABEL_SIZE,
                LABEL_OPACITY * opacity,
            );
            let size = VALUE_SIZE * profile.value_size;
            text(frame, plane, value, value_y, size, opacity);
        };
        const UPPER: [f32; 2] = [1.0154, 0.8707];
        const LOWER: [f32; 2] = [-0.9224, -1.0671];
        if profile.accuracy {
            let accuracy = tally.accuracy();
            let accuracy = accuracy.map_or("--".to_owned(), format_accuracy);
            entry(&left, -SIDE_CENTRE, LOWER, "ACCURACY", &accuracy);
        }
        if profile.misses {
            entry(
                &right,
                SIDE_CENTRE,
                UPPER,
                "MISSES",
                &tally.misses.to_string(),
            );
        }
        if profile.notes {
            entry(
                &right,
                SIDE_CENTRE,
                LOWER,
                "NOTES",
                &format!("{}/{}", tally.hits, tally.judged()),
            );
        }
        self.add_grade(frame, &left, tally.grade());
    }

    fn add_grade(&self, frame: &mut Frame, panel: &Plane, grade: Option<Grade>) {
        if let Some(grade) = grade.filter(|_| self.profile.grade) {
            let position = Vec2::new(-0.4247, 0.9538);
            let size = Vec2::new(0.3194, 0.2993);
            let colour = Vec3::ONE.extend(self.profile.panel_opacity);
            frame.image(Image::Grade(grade), panel, position, size, colour);
        }
    }
}

/// Has no more than two decimal places, and only says 100% if it is.
pub(super) fn format_accuracy(accuracy: f64) -> String {
    let percent = (accuracy * 10_000.0).floor() / 100.0;
    format!("{percent}%")
}

/// How notes fade before they arrive, by how long is left until they do. These
/// and [`chaos`] are based on Sound Space Plus, the old version of the game,
/// copyright (c) 2022 Basil, licensed under MIT:
/// https://github.com/Rhythia/sound-space-plus
struct Vanish {
    start_ms: f32,
    end_ms: f32,
    /// How much of its opacity it loses.
    amount: f32,
}

const GHOST: Vanish = Vanish {
    start_ms: 360.0,
    end_ms: 120.0,
    amount: 1.0,
};
const HALF_GHOST: Vanish = Vanish {
    start_ms: 240.0,
    end_ms: 60.0,
    amount: 0.8,
};

impl Vanish {
    fn opacity(&self, time_left: f32) -> f32 {
        let left = (time_left - self.end_ms) / (self.start_ms - self.end_ms);
        1.0 - self.amount * (1.0 - left.clamp(0.0, 1.0).powf(1.3))
    }
}

/// How far a note is from where it will be hit, which is in a random direction
/// that is always the same for the same note.
fn chaos(index: usize, time_left: f32) -> Vec2 {
    let turn = (index as f64 * 0.754_877_666).sin() * 43758.5453;
    let direction = Vec2::from_angle(turn.fract() as f32 * TAU);
    direction * 2.0 * ((time_left - 250.0).max(0.0) / 400.0).powf(1.5)
}

fn add_glow(
    frame: &mut Frame,
    playfield: &Plane,
    glow: &Glow,
    cursor: Vec2,
    time_ms: f64,
    copy: usize,
    scale: f32,
) {
    for dot in glow.dots(time_ms, copy) {
        let size = Vec2::splat(dot.radius * 2.0 * scale);
        let colour = dot.colour.extend(dot.opacity);
        frame.image(Image::GlowTrail, playfield, dot.position, size, colour);
    }
    let size = Vec2::splat(glow.radius() * 2.0 * scale);
    let colour = glow.colour(time_ms, copy).extend(1.0);
    frame.image(Image::GlowCursor, playfield, cursor, size, colour);
    frame.image(Image::GlowCursorTop, playfield, cursor, size, Vec4::ONE);
}

struct Stamp {
    position: Vec2,
    opacity: f32,
    scale: f32,
}

/// A trail is copies of its image left behind by the cursor, oldest first.
fn trail_stamps(trail: &Trail, size: f32, mover: &dyn Mover, time_ms: f64) -> Vec<Stamp> {
    const STEP_MS: f64 = 0.5;
    let spacing = (trail.spacing * size / 2.0).max(1e-3);
    let steps = (trail.fade_ms.max(0.0) / STEP_MS).ceil() as u32;
    let mut stamps = Vec::new();
    let mut previous = mover.position(time_ms);
    let mut until_next = spacing;
    for step in 1..=steps {
        let next = mover.position(time_ms - f64::from(step) * STEP_MS);
        let distance = previous.distance(next);
        while until_next <= distance {
            let along = until_next / distance;
            let age_ms = (f64::from(step - 1) + f64::from(along)) * STEP_MS;
            let left = 1.0 - (age_ms / trail.fade_ms) as f32;
            if left > 0.0 {
                stamps.push(Stamp {
                    position: previous.lerp(next, along),
                    opacity: trail.opacity * left,
                    scale: if trail.shrinks { left } else { 1.0 },
                });
            }
            until_next += spacing;
        }
        until_next -= distance;
        previous = next;
    }
    stamps.reverse();
    stamps
}

/// Rays are in different places every time the game is played, so these are
/// ones that were seen: their angles, distances from the middle, and times.
const RAYS: [(f32, f32, f64); 11] = [
    (10.2, 2.64, 2500.0),
    (48.6, 2.34, 3080.0),
    (61.8, 2.28, 260.0),
    (74.6, 2.06, 1840.0),
    (156.6, 2.68, 1940.0),
    (165.8, 2.58, 900.0),
    (202.8, 2.00, 3780.0),
    (230.2, 2.08, 3500.0),
    (300.6, 2.08, 1040.0),
    (305.0, 2.08, 760.0),
    (357.8, 2.58, 3220.0),
];

fn add_rays(frame: &mut Frame, rays: &Rays, time_ms: f64) {
    let count = (rays.intensity * RAYS_PER_INTENSITY).round().max(0.0) as usize;
    let extra = (1u32..).map(|i| {
        // These spread out evenly, without an obvious pattern.
        let [angle, radius, time] =
            [0.819_172_5, 0.671_043_6, 0.549_700_5].map(|step| (f64::from(i) * step).fract());
        let radius = 2.0 + 0.7 * radius as f32;
        (360.0 * angle as f32, radius, RAY_LOOP_MS * time)
    });
    let colour = rays.colour.extend(rays.opacity * RAY_OPACITY_SCALE);
    for (degrees, radius, arrival_ms) in RAYS.into_iter().chain(extra).take(count) {
        let left = ((arrival_ms - time_ms).rem_euclid(RAY_LOOP_MS) / RAY_LOOP_MS) as f32;
        let far = left * RAY_DISTANCE;
        // Any closer and it is far outside the screen.
        let near = (far - RAY_LENGTH).max(0.1);
        if far <= near {
            continue;
        }
        let (sin, cos) = (degrees / 360.0 * TAU).sin_cos();
        let centre = Vec2::new(cos, sin) * radius;
        let side = Vec2::new(-sin, cos) * rays.width / 2000.0;
        let corners = [
            (centre - side, far),
            (centre + side, far),
            (centre + side, near),
            (centre - side, near),
        ]
        .map(|(position, depth)| (position.extend(-depth), Vec2::splat(0.5)));
        frame.polygon(Image::None, corners, colour, Vec3::new(1.0, 1.0, 0.0));
    }
}

fn format_time(ms: f64) -> String {
    let seconds = (ms / 1000.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Still;

    impl Mover for Still {
        fn position(&self, _: f64) -> Vec2 {
            Vec2::ZERO
        }
    }

    /// Moves right by 1 every 100 ms.
    struct Moving;

    impl Mover for Moving {
        fn position(&self, time_ms: f64) -> Vec2 {
            Vec2::new(time_ms as f32 / 100.0, 0.0)
        }
    }

    const PLAYFIELD: Plane = Plane {
        origin: Vec3::ZERO,
        right: Vec3::X,
        up: Vec3::Y,
    };

    fn stage(times_ms: &[u32], song_length_ms: f64) -> Stage {
        changed_stage(times_ms, song_length_ms, Changes::default())
    }

    fn changed_stage(times_ms: &[u32], song_length_ms: f64, changes: Changes) -> Stage {
        let notes = times_ms.iter().map(|&time_ms| Note {
            time_ms,
            position: Vec2::ONE,
        });
        Stage::new(
            &notes.collect::<Vec<_>>(),
            "Title".to_owned(),
            song_length_ms,
            Profile::default(),
            vec![Vec3::X, Vec3::Y],
            Performance {
                changes,
                ..Performance::default()
            },
        )
    }

    fn with_mods(times_ms: &[u32], mods: &[Mod]) -> Stage {
        let changes = Changes {
            mods: mods.iter().copied().collect(),
            ..Changes::default()
        };
        changed_stage(times_ms, 0.0, changes)
    }

    /// The depth, opacity and red of each visible note.
    fn visible(stage: &Stage, time_ms: f64) -> Vec<(f32, f32, f32)> {
        let mut frame = Frame::default();
        stage.add_notes(&mut frame, &[PLAYFIELD], time_ms);
        let quads = frame.vertices.chunks(6);
        quads
            .map(|v| (-v[0].position[2], v[0].colour[3], v[0].colour[0]))
            .collect()
    }

    #[test]
    fn notes_approach_fade_in_and_vanish_when_due() {
        let stage = stage(&[1000, 1250, 1500], 0.0);
        assert_eq!(visible(&stage, 0.0), []);
        let [(depth, opacity, red)] = visible(&stage, 250.0)[..] else {
            panic!("expected one note");
        };
        assert!((depth - 30.3).abs() < 1e-3);
        assert!((opacity - 0.5).abs() < 1e-3);
        assert_eq!(red, 1.0);

        // Nearer notes go on top, and keep their own colours.
        let notes = visible(&stage, 1000.0);
        assert_eq!(notes.len(), 2);
        assert!(notes[0].0 > notes[1].0);
        assert_eq!((notes[0].2, notes[1].2), (1.0, 0.0));
        assert_eq!(notes[1].1, 1.0);
        assert_eq!(visible(&stage, 1500.0), []);
    }

    #[test]
    fn notes_approach_the_same_at_any_speed() {
        let changes = Changes {
            speed: 2.0,
            start_ms: 1500,
            ..Changes::default()
        };
        let stage = changed_stage(&[1000, 3500], 5000.0, changes);
        assert_eq!(stage.length_ms(), 2000.0);
        assert_eq!(stage.first_note_ms(), 1000.0);
        let [(depth, opacity, red)] = visible(&stage, 250.0)[..] else {
            panic!("expected one note");
        };
        assert!((depth - 30.3).abs() < 1e-3 && (opacity - 0.5).abs() < 1e-3);
        // It is still the second note.
        assert_eq!(red, 0.0);
    }

    #[test]
    fn ghosts_vanish() {
        let opacity = |mods: &[Mod], time_left: f64| {
            let notes = visible(&with_mods(&[2000], mods), 2000.0 - time_left);
            notes.first().map_or(0.0, |note| note.1)
        };
        assert_eq!(opacity(&[Mod::Ghost], 400.0), 1.0);
        assert!((0.3..0.5).contains(&opacity(&[Mod::Ghost], 240.0)));
        assert_eq!(opacity(&[Mod::Ghost], 100.0), 0.0);
        assert_eq!(opacity(&[Mod::HalfGhost], 250.0), 1.0);
        assert!((opacity(&[Mod::HalfGhost], 30.0) - 0.2).abs() < 1e-3);
        // Fading in still works.
        assert_eq!(opacity(&[Mod::Ghost], 750.0), opacity(&[], 750.0));
    }

    #[test]
    fn hard_rock_and_chaos_move_notes_that_still_get_hit() {
        for mods in [&[Mod::HardRock][..], &[Mod::HardRock, Mod::Chaos]] {
            let stage = with_mods(&[2000, 2400], mods);
            let mut frame = Frame::default();
            stage.add_notes(&mut frame, &[PLAYFIELD], 1900.0);
            let corners: Vec<_> = frame.vertices.iter().rev().take(6).collect();
            let sum: Vec2 = corners.iter().map(|v| Vec2::from_slice(&v.position)).sum();
            let centre = sum / 6.0;
            assert!(centre.abs_diff_eq(Vec2::splat(1.35), 1e-3), "{centre}");
            let cursor = stage.cursors[0].path.position(2000.0);
            assert!(cursor.abs_diff_eq(centre, 1e-2), "{cursor}");
        }
        assert_eq!(chaos(5, 200.0), Vec2::ZERO);
        assert!((chaos(5, 650.0).length() - 2.0).abs() < 1e-3);
        assert_ne!(chaos(5, 650.0), chaos(6, 650.0));
    }

    #[test]
    fn accuracy_is_never_rounded_up() {
        assert_eq!(format_accuracy(1.0), "100%");
        assert_eq!(format_accuracy(0.99999), "99.99%");
        assert_eq!(format_accuracy(212.0 / 230.0), "92.17%");
        assert_eq!(format_accuracy(0.5), "50%");
    }

    #[test]
    fn everything_is_mirrored() {
        let mut stage = stage(&[2000], 0.0);
        stage.set_options(dance::Options {
            tag: 2,
            mirror: 4,
            ..stage.performance.options
        });
        let copies = [0.0, 0.25, 0.5, 0.75].map(|turn| PLAYFIELD.turned(turn * TAU));
        let mut frame = Frame::default();
        stage.add_notes(&mut frame, &copies, 1500.0);
        let notes = frame.vertices.chunks(6);
        let centres: Vec<Vec2> = notes
            .map(|v| {
                v.iter()
                    .map(|v| Vec2::from_slice(&v.position))
                    .sum::<Vec2>()
                    / 6.0
            })
            .collect();
        let expected = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
        for (centre, (x, y)) in centres.iter().zip(expected) {
            assert!(centre.abs_diff_eq(Vec2::new(x, y), 1e-3), "{centres:?}");
        }
        assert_eq!((centres.len(), stage.cursors.len()), (4, 2));
    }

    #[test]
    fn grade_appears_after_the_first_note() {
        let stage = stage(&[1000], 0.0);
        let has_grade = |time_ms| {
            let mut frame = Frame::default();
            stage.add_grade(&mut frame, &PLAYFIELD, stage.results.at(time_ms).grade());
            !frame.draws.is_empty()
        };
        assert!(!has_grade(999.0));
        assert!(has_grade(1000.0));
    }

    #[test]
    fn length_covers_the_song_and_last_note() {
        assert_eq!(stage(&[5000], 0.0).length_ms(), 6000.0);
        assert_eq!(stage(&[], 9000.0).length_ms(), 9000.0);
    }

    #[test]
    fn ends_exactly_when_it_is_told_to() {
        let end = |end_ms| {
            let changes = Changes {
                start_ms: 1000,
                end_ms: Some(end_ms),
                ..Changes::default()
            };
            changed_stage(&[2900, 5000], 0.0, changes).length_ms()
        };
        assert_eq!(end(3000), 2000.0);
        assert_eq!(end(90_000), 5000.0);
    }

    #[test]
    fn trail_fades_behind_the_cursor() {
        let trail = Trail {
            skin: String::new(),
            colour: Vec3::ONE,
            opacity: 0.5,
            fade_ms: 100.0,
            spacing: 0.4,
            shrinks: true,
        };
        // It covers a distance of 1, with 0.1 between each.
        let stamps = trail_stamps(&trail, 0.5, &Moving, 1000.0);
        assert!((9..=10).contains(&stamps.len()));
        let newest = stamps.last().unwrap();
        assert!(newest.position.abs_diff_eq(Vec2::new(9.9, 0.0), 1e-3));
        assert!((newest.opacity - 0.45).abs() < 1e-3 && (newest.scale - 0.9).abs() < 1e-3);
        assert!(stamps[0].opacity < newest.opacity);
        assert!(trail_stamps(&trail, 0.5, &Still, 1000.0).is_empty());
    }

    #[test]
    fn rays_repeat() {
        let rays = Rays {
            colour: Vec3::ONE,
            opacity: 1.0,
            width: 12.0,
            intensity: 0.4,
        };
        let at = |time_ms| {
            let mut frame = Frame::default();
            add_rays(&mut frame, &rays, time_ms);
            frame.vertices.iter().map(|v| v.position[2]).sum::<f32>()
        };
        assert!((at(-1000.0) - at(RAY_LOOP_MS - 1000.0)).abs() < 1e-2);
        assert!((at(0.0) - at(100.0)).abs() > 1e-2);
    }

    #[test]
    fn times() {
        assert_eq!(format_time(0.0), "00:00");
        assert_eq!(format_time(125_999.0), "02:05");
    }
}
