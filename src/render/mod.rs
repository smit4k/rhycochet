//! Drawing, made to look the same as Rhythia does with the player's settings.
//! [`Stage`] decides what a moment of a map looks like, and [`Renderer`] draws
//! it to any texture, whether a window's or not.
//!
//! The game's source isn't available, so the numbers here that aren't settings
//! were measured from recordings and screenshots of it.

mod glow;
mod players;
pub(crate) mod renderer;
mod stage;
pub(crate) mod text;

pub(crate) use players::{colour as player_colour, with_commas};
pub use renderer::{Drawn, Renderer};
pub use stage::{Performance, Stage};

/// Everything needed to draw a map being played.
pub struct Scene {
    pub renderer: Renderer,
    pub stage: Stage,
}
