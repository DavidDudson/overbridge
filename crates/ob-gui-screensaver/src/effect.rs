//! The marks a craft carries for what is happening to it, and the fade a body comes and goes by.

use std::f64::consts::PI;
use std::sync::Arc;

use crate::palette::{self, Colour};
use crate::pen::{self, Point, Ring};
use crate::surface::{Area, Image, Ink, Sprite, SpriteKey, Surface};

/// The bubble over a craft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The agent waits on an answer.
    Question,
    Failing,
    /// A merge conflict.
    Conflict,
}

/// Draw a bubble centred on `at`, above the craft.
pub fn bubble<S: Surface + ?Sized>(onto: &mut S, at: Point, mark: Mark) {
    let at = Point::new(
        f64::from(pen::whole(at.across)),
        f64::from(pen::whole(at.down)),
    );
    let colour = match mark {
        Mark::Question => palette::AMBER,
        Mark::Failing => palette::RED,
        Mark::Conflict => palette::PURPLE,
    };
    pen::block(onto, at.moved(-3.0, -4.0), (7, 9), palette::BLACK);
    pen::block(onto, at.moved(-4.0, -3.0), (9, 7), palette::BLACK);
    pen::block(onto, at.moved(-3.0, -3.0), (7, 7), colour);
    pen::dot(onto, at.moved(0.0, 4.0), colour);
    match mark {
        Mark::Question => pen::dots(
            onto,
            at,
            &[(-1, -2), (0, -2), (1, -2), (1, -1), (0, 0), (0, 2)],
            palette::BLACK,
        ),
        Mark::Failing => {
            pen::block(onto, at.moved(0.0, -2.0), (1, 3), palette::BLACK);
            pen::dot(onto, at.moved(0.0, 2.0), palette::BLACK);
        }
        Mark::Conflict => {
            pen::line(
                onto,
                at.moved(-2.0, -2.0),
                at.moved(2.0, 2.0),
                palette::BLACK,
            );
            pen::line(
                onto,
                at.moved(2.0, -2.0),
                at.moved(-2.0, 2.0),
                palette::BLACK,
            );
        }
    }
}

/// Arcs crackling round a hull with a merge conflict.
pub fn arcs<S: Surface + ?Sized>(onto: &mut S, at: Point, clock: f64) {
    let jitter = pen::whole((clock * 9.0).floor());
    for arc in 0_u8..3 {
        let start = clock * 1.6 + f64::from(arc) * 2.09;
        let seed = jitter.saturating_add(i32::from(arc));
        let mut from = at.moved(start.cos() * 17.0, start.sin() * 12.0);
        for step in 1_u8..=4 {
            let angle = start + f64::from(step) * 0.28;
            let kink = seed
                .saturating_mul(7)
                .saturating_add(i32::from(step).saturating_mul(5));
            let reach = 17.0 + f64::from(kink.rem_euclid(5)) - 2.0;
            let to = at.moved(angle.cos() * reach, angle.sin() * reach * 0.72);
            let colour = if step % 2 == 1 {
                palette::PURPLE
            } else {
                palette::PALE_PURPLE
            };
            pen::line(onto, from, to, colour);
            from = to;
        }
    }
}

/// The buoy a blocked craft is moored to, its line to the stern and its slow red lamp.
pub fn mooring<S: Surface + ?Sized>(onto: &mut S, craft: Point, buoy: Point, clock: f64) {
    let buoy = buoy.moved(0.0, (clock * 0.8).sin() * 1.5);
    for step in 0_u8..=14 {
        let part = f64::from(step) / 14.0;
        let at = Point::new(
            buoy.across + (craft.across - 14.0 - buoy.across) * part,
            buoy.down + (craft.down - buoy.down) * part + (part * PI).sin() * 4.0,
        );
        pen::dot(
            onto,
            at,
            if step % 2 == 1 {
                palette::FAINT
            } else {
                palette::GREY
            },
        );
    }
    pen::block(onto, buoy.moved(-4.0, -3.0), (9, 8), palette::BLACK);
    for stripe in 0_u8..7 {
        let colour: Colour = if (stripe / 2) % 2 == 1 {
            palette::WHITE
        } else {
            palette::DARK_RED
        };
        pen::block(
            onto,
            buoy.moved(f64::from(stripe) - 3.0, -2.0),
            (1, 6),
            colour,
        );
    }
    let lit = (clock * 0.5) % 1.0 < 0.5;
    let lamp = buoy.moved(0.0, -5.0);
    pen::block(onto, buoy.moved(-1.0, -6.0), (3, 3), palette::BLACK);
    pen::dot(onto, lamp, if lit { palette::RED } else { palette::EMBER });
    if lit {
        Ring {
            every: 2,
            ..Ring::new(4.0, 4.0)
        }
        .draw(onto, lamp, palette::DARK_RED);
    }
}

/// Paints through to `onto` drawn in toward a centre, for a craft that shrinks away.
#[derive(Debug)]
pub struct Shrunk<'onto, S: Surface + ?Sized> {
    onto: &'onto mut S,
    centre: Point,
    /// Sixteenths of full size.
    level: u8,
}

impl<'onto, S: Surface + ?Sized> Shrunk<'onto, S> {
    /// `size` runs from 0, nothing, to 1, full size.
    pub fn new(onto: &'onto mut S, centre: Point, size: f64) -> Self {
        let level = u8::try_from(pen::whole(size.clamp(0.0, 1.0) * 16.0)).unwrap_or(0);
        Self {
            onto,
            centre,
            level,
        }
    }

    fn size(&self) -> f64 {
        f64::from(self.level) / 16.0
    }

    /// Where the pixel at `(col, row)` lands.
    fn drawn_in(&self, col: f64, row: f64) -> (i32, i32) {
        let size = self.size();
        (
            pen::whole(self.centre.across + (col - self.centre.across) * size),
            pen::whole(self.centre.down + (row - self.centre.down) * size),
        )
    }
}

impl<S: Surface + ?Sized> Surface for Shrunk<'_, S> {
    fn rect(&mut self, area: Area, ink: Ink) {
        if self.level == 0 {
            return;
        }
        let (left, top) = self.drawn_in(f64::from(area.left), f64::from(area.top));
        let scaled = |side: u32| pen::count(f64::from(side) * self.size()).max(1);
        let area = Area {
            left,
            top,
            width: scaled(area.width),
            height: scaled(area.height),
        };
        self.onto.rect(area, ink);
    }

    fn sprite(&mut self, sprite: &Sprite, left: i32, top: i32, alpha: u8) {
        if self.level == 0 {
            return;
        }
        let image = &sprite.image;
        let size = self.size();
        let scaled = |side: u32| pen::count(f64::from(side) * size).max(1);
        let mut small = Image::new(scaled(image.width()), scaled(image.height()));
        let area = Area {
            left: 0,
            top: 0,
            width: small.width(),
            height: small.height(),
        };
        for (col, row) in area.pixels() {
            let from = |at: i32| pen::whole((f64::from(at) / size).floor());
            if let Some(colour) = image.get(from(col), from(row)) {
                let pixel = Area {
                    left: col,
                    top: row,
                    width: 1,
                    height: 1,
                };
                small.rect(pixel, colour.into());
            }
        }
        let (left, top) = self.drawn_in(f64::from(left), f64::from(top));
        let key = SpriteKey::Shrunk {
            of: Box::new(sprite.key.clone()),
            level: self.level,
        };
        let small = Sprite {
            key,
            image: Arc::new(small),
        };
        self.onto.sprite(&small, left, top, alpha);
    }
}

/// Paints through to `onto` only where an ordered dither lets it, to ease something in or out.
#[derive(Debug)]
pub struct Dithered<'onto, S: Surface + ?Sized> {
    onto: &'onto mut S,
    /// How many of 16 pixels show.
    level: u8,
}

impl<'onto, S: Surface + ?Sized> Dithered<'onto, S> {
    /// `shown` runs from 0, nothing, to 1, everything.
    pub fn new(onto: &'onto mut S, shown: f64) -> Self {
        let level = u8::try_from(pen::whole(shown.clamp(0.0, 1.0) * 16.0)).unwrap_or(0);
        Self { onto, level }
    }

    fn shows(&self, col: i32, row: i32) -> bool {
        pen::bayer(f64::from(col.rem_euclid(4)), f64::from(row.rem_euclid(4)))
            < f64::from(self.level) / 16.0
    }

    /// The bitmap with the hidden pixels cut out, for where it lands.
    fn thinned(&self, sprite: &Sprite, left: i32, top: i32) -> Sprite {
        let image = &sprite.image;
        let mut kept = Image::new(image.width(), image.height());
        let area = Area {
            left: 0,
            top: 0,
            width: image.width(),
            height: image.height(),
        };
        for (col, row) in area.pixels() {
            let shown = self.shows(left.saturating_add(col), top.saturating_add(row));
            if let Some(colour) = image.get(col, row).filter(|_| shown) {
                kept.rect(
                    Area {
                        left: col,
                        top: row,
                        width: 1,
                        height: 1,
                    },
                    colour.into(),
                );
            }
        }
        let phase = |at: i32| u8::try_from(at.rem_euclid(4)).unwrap_or(0);
        let key = SpriteKey::Dithered {
            of: Box::new(sprite.key.clone()),
            phase: (phase(left), phase(top)),
            level: self.level,
        };
        Sprite {
            key,
            image: Arc::new(kept),
        }
    }
}

impl<S: Surface + ?Sized> Surface for Dithered<'_, S> {
    fn rect(&mut self, area: Area, ink: Ink) {
        for (col, row) in area.pixels() {
            if self.shows(col, row) {
                self.onto.rect(
                    Area {
                        left: col,
                        top: row,
                        width: 1,
                        height: 1,
                    },
                    ink,
                );
            }
        }
    }

    fn sprite(&mut self, sprite: &Sprite, left: i32, top: i32, alpha: u8) {
        match self.level {
            0 => {}
            16.. => self.onto.sprite(sprite, left, top, alpha),
            _ => {
                let thinned = self.thinned(sprite, left, top);
                self.onto.sprite(&thinned, left, top, alpha);
            }
        }
    }
}
