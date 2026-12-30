//! The screensaver's art, the fleet it shows and how that fleet moves. Everything paints onto a [`Surface`]: a [`DrawList`] for a toolkit to paint, or an [`Image`].
//!
//! All units are art pixels. A painter scales them by a whole number.

#![expect(
    clippy::suboptimal_flops,
    reason = "the pixel maths is the design's; mul_add rounds differently and moves pixels"
)]

pub mod body;
pub mod config;
pub mod craft;
pub mod effect;
pub mod fleet;
pub mod font;
pub mod palette;
mod pen;
mod seed;
pub mod sim;
pub mod sky;
mod surface;

pub use config::ScreensaverSection;
pub use pen::Point;
pub use surface::{Area, DrawList, Image, Ink, Op, Sprite, SpriteKey, Sprites, Surface};
