//! Text layout, and a texture holding every glyph used so far.

use std::collections::HashMap;

use anyhow::{Context, Result};
use glam::Vec2;
use swash::scale::image::Image as GlyphImage;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Vector;
use swash::{CacheKey, FontRef};

pub const ATLAS_SIZE: u32 = 2048;
/// Space around each glyph, so that filtering doesn't pick up its neighbours.
const PADDING: u32 = 2;

/// A character in some text, with distances relative to the font size.
pub struct Glyph {
    /// The bottom left corner, relative to the start of the baseline. Y is up.
    pub position: Vec2,
    pub size: Vec2,
    /// The top left and bottom right in the atlas, from 0 to 1.
    pub uv: [Vec2; 2],
}

/// Pixels to be copied into the atlas texture.
pub struct Upload {
    pub origin: [u32; 2],
    pub size: [u32; 2],
    /// One byte per pixel.
    pub alpha: Vec<u8>,
}

struct Font {
    data: FontData,
    offset: u32,
    key: CacheKey,
}

pub type FontData = Box<dyn AsRef<[u8]> + Send>;

impl Font {
    fn new(data: FontData) -> Result<Self> {
        let font = FontRef::from_index((*data).as_ref(), 0).context("not a usable font")?;
        Ok(Self {
            offset: font.offset,
            key: font.key,
            data,
        })
    }

    fn get(&self) -> FontRef<'_> {
        FontRef {
            data: (*self.data).as_ref(),
            offset: self.offset,
            key: self.key,
        }
    }

    fn has(&self, character: char) -> bool {
        self.get().charmap().map(character) != 0
    }

    /// How far a character moves the ones after it, relative to the font size.
    fn advance(&self, character: char) -> f32 {
        let font = self.get();
        let id = font.charmap().map(character);
        font.glyph_metrics(&[]).scale(1.0).advance_width(id)
    }
}

/// How glyphs line up with pixels.
#[derive(Clone, Copy, PartialEq)]
pub enum Alignment {
    /// Not at all, for text that isn't drawn flat on the screen.
    Free,
    /// Each is drawn where it falls between pixels, to a quarter of one. The
    /// start of the text must be on a whole pixel.
    Pixels,
}

/// The font and character to draw, and how far it moves the ones after it
/// relative to the font size.
#[derive(Clone, Copy)]
struct Found {
    font: usize,
    character: char,
    advance: f32,
}

/// A character of a font, its size in pixels, and how many quarters of a pixel
/// to the right it is drawn.
type GlyphKey = (usize, char, u32, u8);

pub struct Typesetter {
    fonts: Vec<Font>,
    /// How many fonts there are before those for characters they lack.
    main_fonts: usize,
    scaler: ScaleContext,
    /// What is drawn for a character in one of the main fonts.
    found: HashMap<(usize, char), Found>,
    /// `None` for those with nothing to draw, such as spaces.
    atlas: HashMap<GlyphKey, Option<AtlasEntry>>,
    uploads: Vec<Upload>,
    // Glyphs are packed left to right in rows.
    next: [u32; 2],
    row_height: u32,
}

#[derive(Clone, Copy)]
struct AtlasEntry {
    origin: [u32; 2],
    size: [u32; 2],
    /// From the start of the baseline to the top left corner. Y is up.
    offset: [i32; 2],
}

impl Typesetter {
    /// Text can be in any of `fonts`. If they don't have a character, then
    /// `fallbacks` are tried.
    pub fn new(fonts: Vec<FontData>, fallbacks: Vec<FontData>) -> Result<Self> {
        let main_fonts = fonts.len();
        let fonts = fonts.into_iter().chain(fallbacks).map(Font::new);
        Ok(Self {
            fonts: fonts.collect::<Result<_>>()?,
            main_fonts,
            found: HashMap::new(),
            scaler: ScaleContext::new(),
            atlas: HashMap::new(),
            uploads: Vec::new(),
            next: [PADDING; 2],
            row_height: 0,
        })
    }

    /// The images of glyphs used for the first time since this was last called.
    pub fn take_uploads(&mut self) -> Vec<Upload> {
        std::mem::take(&mut self.uploads)
    }

    /// Forgets every glyph, for when the sizes needed have changed.
    pub fn clear(&mut self) {
        self.atlas.clear();
        self.uploads.clear();
        self.next = [PADDING; 2];
        self.row_height = 0;
    }

    /// Lays out a line, returning its glyphs and width. As in the game, there
    /// is no kerning, and characters that no font has become "?".
    pub fn lay_out(
        &mut self,
        text: &str,
        font: usize,
        pixels: u32,
        alignment: Alignment,
    ) -> (Vec<Glyph>, f32) {
        let scale = 1.0 / pixels as f32;
        let mut glyphs = Vec::new();
        let mut width = 0.0;
        for character in text.chars() {
            let found = self.find(font, character);
            let (start, quarters) = match alignment {
                Alignment::Free => (width, 0),
                Alignment::Pixels => {
                    let quarters = (width * pixels as f32 * 4.0).round();
                    let whole = (quarters / 4.0).floor();
                    (whole * scale, (quarters - whole * 4.0) as u8)
                }
            };
            if let Some(entry) = self.atlas_entry((found.font, found.character, pixels, quarters)) {
                let origin = Vec2::from(entry.origin.map(|v| v as f32));
                let size = Vec2::from(entry.size.map(|v| v as f32));
                let top_left = Vec2::from(entry.offset.map(|v| v as f32));
                glyphs.push(Glyph {
                    position: Vec2::new(start, 0.0) + (top_left - Vec2::Y * size.y) * scale,
                    size: size * scale,
                    uv: [origin, origin + size].map(|v| v / ATLAS_SIZE as f32),
                });
            }
            width += found.advance;
        }
        (glyphs, width)
    }

    /// The width that text would have, relative to the font size.
    pub fn width(&mut self, text: &str, font: usize) -> f32 {
        text.chars()
            .map(|character| self.find(font, character).advance)
            .sum()
    }

    fn find(&mut self, font: usize, character: char) -> Found {
        let (fonts, main_fonts) = (&self.fonts, self.main_fonts);
        *self.found.entry((font, character)).or_insert_with(|| {
            let (font, character) = std::iter::once(font)
                .chain(main_fonts..fonts.len())
                .find(|&font| fonts[font].has(character))
                .map_or((font, '?'), |font| (font, character));
            let advance = fonts[font].advance(character);
            Found {
                font,
                character,
                advance,
            }
        })
    }

    fn atlas_entry(&mut self, key: GlyphKey) -> Option<AtlasEntry> {
        if let Some(entry) = self.atlas.get(&key) {
            return *entry;
        }
        let (font, character, pixels, quarters) = key;
        let font = self.fonts[font].get();
        let mut scaler = self.scaler.builder(font).size(pixels as f32).build();
        let image = Render::new(&[Source::Outline])
            .offset(Vector::new(f32::from(quarters) / 4.0, 0.0))
            .render(&mut scaler, font.charmap().map(character));
        let entry = image.and_then(|image| self.add_to_atlas(image));
        self.atlas.insert(key, entry);
        entry
    }

    /// Returns `None` if there is nothing to draw, or no room left.
    fn add_to_atlas(&mut self, image: GlyphImage) -> Option<AtlasEntry> {
        let size = [image.placement.width, image.placement.height];
        if size.contains(&0) {
            return None;
        }
        if self.next[0] + size[0] + PADDING > ATLAS_SIZE {
            self.next = [PADDING, self.next[1] + self.row_height + PADDING];
            self.row_height = 0;
        }
        let origin = self.next;
        if origin[0] + size[0] > ATLAS_SIZE || origin[1] + size[1] > ATLAS_SIZE {
            return None;
        }
        self.next[0] += size[0] + PADDING;
        self.row_height = self.row_height.max(size[1]);
        self.uploads.push(Upload {
            origin,
            size,
            alpha: image.data,
        });
        Some(AtlasEntry {
            origin,
            size,
            offset: [image.placement.left, image.placement.top],
        })
    }
}
