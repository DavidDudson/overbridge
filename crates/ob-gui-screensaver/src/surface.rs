//! What art paints onto, and the bitmaps it keeps.

use std::collections::HashMap;
use std::sync::Arc;

use crate::palette::Colour;

/// Cached bitmaps kept before the cache starts over.
const CACHE_LIMIT: usize = 2048;

/// A colour and how much of it covers what is underneath; 255 covers it all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ink {
    pub colour: Colour,
    pub alpha: u8,
}

impl From<Colour> for Ink {
    fn from(colour: Colour) -> Self {
        Self {
            colour,
            alpha: u8::MAX,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    /// Every pixel of the area, row by row.
    pub(crate) fn pixels(self) -> impl Iterator<Item = (i32, i32)> {
        let right = self.left.saturating_add_unsigned(self.width);
        let bottom = self.top.saturating_add_unsigned(self.height);
        (self.top..bottom).flat_map(move |row| (self.left..right).map(move |col| (col, row)))
    }
}

/// A bitmap with see-through pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    cells: Vec<Option<Colour>>,
}

impl Image {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let len = usize::try_from(width.saturating_mul(height)).unwrap_or(0);
        Self {
            width,
            height,
            cells: vec![None; len],
        }
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The colour at a pixel; `None` where nothing was painted or outside the image.
    #[must_use]
    pub fn get(&self, col: i32, row: i32) -> Option<Colour> {
        self.cells.get(self.index(col, row)?).copied().flatten()
    }

    /// Straight RGBA bytes, row by row.
    pub fn rgba(&self) -> impl Iterator<Item = u8> + '_ {
        self.cells
            .iter()
            .flat_map(|cell| cell.map_or([0; 4], Colour::rgba))
    }

    fn index(&self, col: i32, row: i32) -> Option<usize> {
        let col = u32::try_from(col).ok().filter(|col| *col < self.width)?;
        let row = u32::try_from(row).ok().filter(|row| *row < self.height)?;
        usize::try_from(row.checked_mul(self.width)?.checked_add(col)?).ok()
    }

    fn put(&mut self, col: i32, row: i32, ink: Ink) {
        let Some(index) = self.index(col, row) else {
            return;
        };
        if let Some(cell) = self.cells.get_mut(index) {
            *cell = Some(match ink.alpha {
                u8::MAX => ink.colour,
                alpha => ink.colour.over(cell.unwrap_or(crate::palette::VOID), alpha),
            });
        }
    }
}

/// What makes two cached bitmaps the same one. A painter keys its scaled copies on it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpriteKey {
    Craft {
        race: crate::craft::Race,
        hull: crate::craft::Hull,
        heading: u8,
        light: Colour,
    },
    Globe {
        body: crate::body::Body,
        part: u8,
        frame: u8,
    },
    Rock {
        radius: u8,
        seed: u8,
        frame: u8,
    },
    Word {
        text: String,
        colour: Colour,
    },
    Sky {
        width: u32,
        height: u32,
    },
    Orbits {
        width: u32,
        height: u32,
        /// The bits of how far past a whole pixel, across and down, the centre is.
        part: (u64, u64),
    },
    /// Another bitmap at so many sixteenths of its size.
    Shrunk {
        of: Box<Self>,
        level: u8,
    },
    /// Another bitmap with some of its pixels dithered away.
    Dithered {
        of: Box<Self>,
        phase: (u8, u8),
        level: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sprite {
    pub(crate) key: SpriteKey,
    pub(crate) image: Arc<Image>,
}

impl Sprite {
    #[must_use]
    pub const fn key(&self) -> &SpriteKey {
        &self.key
    }

    #[must_use]
    pub const fn image(&self) -> &Arc<Image> {
        &self.image
    }
}

/// Bitmaps already drawn, so a frame only draws what it has not seen.
#[derive(Debug, Default)]
pub struct Sprites {
    cached: HashMap<SpriteKey, Sprite>,
    /// Apart from the rest and one at a time: it is screen sized, so a resize must not pile them up.
    backdrop: Option<Sprite>,
    /// Screen sized too, so held like the backdrop.
    orbits: Option<Sprite>,
}

impl Sprites {
    pub(crate) fn backdrop_or(&mut self, key: SpriteKey, build: impl FnOnce() -> Image) -> Sprite {
        only(&mut self.backdrop, key, build)
    }

    pub(crate) fn orbits_or(&mut self, key: SpriteKey, build: impl FnOnce() -> Image) -> Sprite {
        only(&mut self.orbits, key, build)
    }

    pub(crate) fn get_or(&mut self, key: SpriteKey, build: impl FnOnce() -> Image) -> Sprite {
        if let Some(sprite) = self.cached.get(&key) {
            return sprite.clone();
        }
        if self.cached.len() >= CACHE_LIMIT {
            self.cached.clear();
        }
        let sprite = Sprite {
            key: key.clone(),
            image: Arc::new(build()),
        };
        self.cached.insert(key, sprite.clone());
        sprite
    }
}

/// The one bitmap the slot holds, made again when the key changes.
fn only(slot: &mut Option<Sprite>, key: SpriteKey, build: impl FnOnce() -> Image) -> Sprite {
    if let Some(sprite) = slot.as_ref().filter(|sprite| sprite.key == key) {
        return sprite.clone();
    }
    let sprite = Sprite {
        key,
        image: Arc::new(build()),
    };
    *slot = Some(sprite.clone());
    sprite
}

pub trait Surface {
    fn rect(&mut self, area: Area, ink: Ink);
    fn sprite(&mut self, sprite: &Sprite, left: i32, top: i32, alpha: u8);
}

impl Surface for Image {
    fn rect(&mut self, area: Area, ink: Ink) {
        for (col, row) in area.pixels() {
            self.put(col, row, ink);
        }
    }

    fn sprite(&mut self, sprite: &Sprite, left: i32, top: i32, alpha: u8) {
        let area = Area {
            left: 0,
            top: 0,
            width: sprite.image.width,
            height: sprite.image.height,
        };
        for (col, row) in area.pixels() {
            if let Some(colour) = sprite.image.get(col, row) {
                self.put(
                    left.saturating_add(col),
                    top.saturating_add(row),
                    Ink { colour, alpha },
                );
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Quad {
        area: Area,
        ink: Ink,
    },
    Sprite {
        sprite: Sprite,
        left: i32,
        top: i32,
        alpha: u8,
    },
}

/// A frame, back to front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawList {
    ops: Vec<Op>,
}

impl DrawList {
    #[must_use]
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// Rasterise the frame.
    pub fn render(&self, onto: &mut Image) {
        for op in &self.ops {
            match op {
                Op::Quad { area, ink } => onto.rect(*area, *ink),
                Op::Sprite {
                    sprite,
                    left,
                    top,
                    alpha,
                } => onto.sprite(sprite, *left, *top, *alpha),
            }
        }
    }
}

impl Surface for DrawList {
    fn rect(&mut self, area: Area, ink: Ink) {
        self.ops.push(Op::Quad { area, ink });
    }

    fn sprite(&mut self, sprite: &Sprite, left: i32, top: i32, alpha: u8) {
        self.ops.push(Op::Sprite {
            sprite: sprite.clone(),
            left,
            top,
            alpha,
        });
    }
}
