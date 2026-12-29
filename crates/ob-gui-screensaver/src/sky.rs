//! The backdrop: nebulae, twinkling stars and the two orbits.

use std::f64::consts::TAU;

use crate::palette;
use crate::pen::{self, Point};
use crate::surface::{Image, Sprite, SpriteKey, Sprites, Surface};

/// The minimal standard generator, so a sky is the same every time.
#[derive(Debug)]
struct Seed(u64);

impl Seed {
    fn next(&mut self) -> f64 {
        const MODULUS: u32 = u32::MAX / 2;
        self.0 = self
            .0
            .wrapping_mul(16_807)
            .checked_rem(u64::from(MODULUS))
            .unwrap_or(1);
        f64::from(u32::try_from(self.0).unwrap_or(0)) / f64::from(MODULUS)
    }
}

/// How many still dots a backdrop of this size has.
fn specks(width: u32, height: u32) -> u32 {
    pen::count((f64::from(width) * f64::from(height) / 620.0).ceil())
}

fn clouds(width: u32, height: u32) -> Image {
    let mut image = Image::new(width, height);
    pen::block(&mut image, Point::default(), (width, height), palette::SKY);
    for (col, row) in (0..height).flat_map(|row| (0..width).map(move |col| (col, row))) {
        let (col, row) = (f64::from(col), f64::from(row));
        let haze = (col * 0.013 + 1.0).sin() * (row * 0.018 + 2.0).cos()
            + 0.6 * (col * 0.024 - row * 0.021).sin()
            + 0.35 * (col * 0.055 + row * 0.04).sin();
        let dither = pen::bayer(col, row);
        if haze * 0.7 - 0.15 > dither {
            pen::dot(&mut image, Point::new(col, row), palette::NEBULA_BLUE);
        } else if -haze * 0.7 - 0.2 > dither {
            pen::dot(&mut image, Point::new(col, row), palette::NEBULA_PLUM);
        }
    }
    let mut seed = Seed(11);
    let dots = [palette::DIM, palette::FAINT, palette::FAINT, palette::MUTED];
    for (_, colour) in (0..specks(width, height)).zip(dots.into_iter().cycle()) {
        let col = seed.next() * f64::from(width);
        let row = seed.next() * f64::from(height);
        pen::dot(&mut image, Point::new(col, row), colour);
    }
    image
}

/// The still backdrop, as large as asked.
pub fn backdrop(sprites: &mut Sprites, width: u32, height: u32) -> Sprite {
    let key = SpriteKey::Sky { width, height };
    sprites.backdrop_or(key, || clouds(width, height))
}

/// Thirty stars over a scene of this size; every fifth is large and flares.
pub fn stars<S: Surface + ?Sized>(onto: &mut S, width: u32, height: u32, clock: f64) {
    // The stars carry on the backdrop's sequence, past the two draws of each still dot.
    let mut seed = Seed(11);
    for _ in 0..specks(width, height) {
        seed.next();
        seed.next();
    }
    for index in 0_u8..30 {
        let at = Point::new(
            seed.next() * f64::from(width),
            seed.next() * f64::from(height),
        );
        let twinkle = (clock * 0.8 + seed.next() * 27.0).sin();
        pen::dot(
            onto,
            at,
            if twinkle > 0.3 {
                palette::WHITE
            } else {
                palette::MUTED
            },
        );
        if index % 5 == 0 && twinkle > 0.75 {
            pen::block(onto, at.moved(-1.0, 0.0), (3, 1), palette::FAINT);
            pen::block(onto, at.moved(0.0, -1.0), (1, 3), palette::FAINT);
            pen::dot(onto, at, palette::WHITE);
        }
    }
}

/// The two dotted orbits and the asteroid belt, for a system centred on `centre`. The design is 640 by 360.
pub fn orbits<S: Surface + ?Sized>(
    onto: &mut S,
    centre: Point,
    (width, height): (u32, u32),
    clock: f64,
) {
    let (wide, high) = (f64::from(width) / 640.0, f64::from(height) / 360.0);
    for (across, down) in [(264.0, 132.0), (148.0, 63.0)] {
        let steps = ((across + down) * wide * 0.8).floor();
        for step in 0..pen::count(steps) {
            let angle = f64::from(step) / steps * TAU;
            let at = centre.moved(angle.cos() * across * wide, angle.sin() * down * high);
            pen::dot(onto, at, palette::ORBIT);
        }
    }
    for index in 0_u8..90 {
        let rock = f64::from(index);
        let angle = rock * 2.4 + clock * (0.01 + f64::from(index % 7) * 0.0006);
        let stray = 1.0 + ((rock * 37.0) % 19.0 - 9.0) / 130.0;
        let at = centre.moved(
            angle.cos() * 208.0 * stray * wide,
            angle.sin() * 97.0 * stray * high,
        );
        pen::dot(
            onto,
            at,
            if index % 4 == 0 {
                palette::FAINT
            } else {
                palette::DIM
            },
        );
    }
}
