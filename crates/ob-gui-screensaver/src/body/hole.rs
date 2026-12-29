//! The black hole every merge falls into.

use std::f64::consts::TAU;

use super::{Body, frame};
use crate::palette;
use crate::pen::{self, Point};
use crate::surface::{Image, SpriteKey, Sprites, Surface};

/// Brightness of the accretion disc, a flat ellipse of swirling gas.
fn disc(col: f64, row: f64, swirl: f64) -> f64 {
    let flat = row / 0.24;
    let reach = col.hypot(flat);
    if reach <= 21.0 || reach >= 58.0 {
        return 0.0;
    }
    let angle = flat.atan2(col);
    (1.0 - (reach - 29.0).abs() / 30.0)
        * (0.72
            + 0.3 * (angle * 2.0 + reach * 0.22 - swirl).sin()
            + 0.16 * (angle * 5.0 - reach * 0.4 - swirl * 2.0).sin())
        * (1.05 - col / 150.0)
}

/// Brightness of the light bent round the horizon.
fn halo(col: f64, row: f64, swirl: f64) -> f64 {
    let from = col.hypot(row);
    if from <= 16.0 || from >= 25.0 {
        return 0.0;
    }
    (1.0 - (from - 16.0) / 9.0)
        * if row < 0.0 { 1.1 } else { 0.7 }
        * (0.9 + 0.15 * (row.atan2(col) * 4.0 - swirl).sin())
}

fn paint(image: &mut Image, spot: Point, col: f64, row: f64, swirl: f64) {
    let from = col.hypot(row);
    let gas = disc(col, row, swirl);
    let bent = halo(col, row, swirl);
    if from <= 16.2 && !(row > 0.0 && gas > 0.0) {
        pen::dot(image, spot, palette::HORIZON);
        return;
    }
    let near = row > 0.0;
    let light = match () {
        () if from > 16.0 && from < 17.4 && row < 3.0 => 1.15,
        () if near => gas.max(if from > 16.0 { bent } else { 0.0 }),
        () => (gas * 0.9).max(bent),
    };
    let level = (light * 5.0 + pen::bayer(col + 64.0, row + 64.0) - 0.5).floor();
    if level >= 1.0 {
        pen::dot(image, spot, pen::shade(&palette::DISC, level));
    }
}

fn hole(step: u8) -> Image {
    let swirl = f64::from(step) / 40.0 * TAU;
    pen::tile(128, |image, middle| {
        for row in -34_i8..=34 {
            for col in -60_i8..=60 {
                let (col, row) = (f64::from(col), f64::from(row));
                paint(image, middle.moved(col, row), col, row, swirl);
            }
        }
    })
}

pub(super) fn draw<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    let step = frame(clock * 8.0, 40);
    let key = SpriteKey::Globe {
        body: Body::Merge,
        part: 0,
        frame: step,
    };
    pen::stamp(onto, &sprites.get_or(key, || hole(step)), at);
}
