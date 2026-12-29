//! Loose rock: the lint belt and the comet for any other check.

use std::f64::consts::TAU;

use super::{Scene, frame};
use crate::palette;
use crate::pen::{self, Point};
use crate::surface::{Image, SpriteKey, Sprites, Surface};

/// One tumbling stone, lit from the top left.
fn boulder(radius: u8, seed: u8, step: u8) -> Image {
    let turn = f64::from(step) / 16.0 * TAU;
    let (size, seed) = (f64::from(radius), f64::from(seed));
    let reach = i32::from(radius).saturating_add(2);
    pen::tile(20, |image, middle| {
        for (col, row) in pen::square(reach) {
            let from = col.hypot(row);
            let angle = row.atan2(col) - turn;
            let knobs = 0.16 * (angle * 3.0 + seed).sin() + 0.12 * (angle * 5.0 + seed * 2.0).sin();
            if from > size * (1.0 + knobs) {
                continue;
            }
            let pit = if (angle * 4.0 + seed).sin() * from > size * 0.55 {
                -0.35
            } else {
                0.0
            };
            let light = (-col * 0.6 - row * 0.7) / size + 0.25 + pit;
            let level = (1.0 - light) * 1.9 + pen::bayer(col + 32.0, row + 32.0) - 0.5;
            pen::dot(
                image,
                middle.moved(col, row),
                pen::shade(&palette::ROCK, level),
            );
        }
    })
}

fn stone<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    (radius, seed): (u8, u8),
    spin: f64,
) {
    let step = frame(spin, 16);
    let key = SpriteKey::Rock {
        radius,
        seed,
        frame: step,
    };
    pen::stamp(
        onto,
        &sprites.get_or(key, || boulder(radius, seed, step)),
        at,
    );
}

/// Stones circling a point, the far ones first.
pub(super) fn belt<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    // Start angle, distance, radius and tumble of each stone.
    let stones: [(f64, f64, u8, f64); 10] = [
        (0.0, 0.0, 6, 0.5),
        (1.0, 11.0, 4, -0.8),
        (2.3, 13.0, 3, 1.0),
        (3.3, 11.0, 4, 0.7),
        (4.4, 13.0, 2, -1.2),
        (5.3, 12.0, 3, 0.9),
        (0.4, 17.0, 2, 1.4),
        (2.9, 18.0, 1, 1.0),
        (4.9, 18.0, 2, -1.0),
        (1.7, 17.0, 1, 1.0),
    ];
    let mut placed: Vec<_> = (0_u8..)
        .zip(stones)
        .map(|(seed, (start, far, radius, tumble))| {
            let angle = start + clock * (0.09 + far * 0.001);
            (
                angle.cos() * far,
                angle.sin() * far * 0.72,
                radius,
                seed,
                tumble,
            )
        })
        .collect();
    placed.sort_by(|one, two| one.1.total_cmp(&two.1));
    for (across, down, radius, seed, tumble) in placed {
        stone(
            onto,
            sprites,
            at.moved(across, down),
            (radius, seed),
            clock * tumble,
        );
    }
    for index in 0_u8..12 {
        let angle = f64::from(index) * 1.7 + clock * 0.12;
        let far = 9.0 + f64::from(index.saturating_mul(7) % 13);
        let [light, dark] = palette::DUST;
        let colour = if index % 2 == 1 { dark } else { light };
        pen::dot(
            onto,
            at.moved(angle.cos() * far, angle.sin() * far * 0.72),
            colour,
        );
    }
}

fn tail<S: Surface + ?Sized>(onto: &mut S, at: Point, scene: &Scene) {
    let (sin, cos) = scene.away.sin_cos();
    let clock = scene.clock;
    let [bright, mid, faint] = palette::COMET;
    for step in 0_u8..34 {
        let far = f64::from(step);
        let wide = 5.0 * (1.0 - far / 40.0) + (far * 0.4 - clock * 3.0).sin() * 0.8;
        for side in (-7_i8..=7).map(f64::from).filter(|side| side.abs() <= wide) {
            let density = (1.0 - far / 34.0) * (1.1 - side.abs() / 9.0);
            let spot = at.moved(cos * far - sin * side, sin * far + cos * side);
            let dither = pen::bayer(
                f64::from(pen::whole(spot.across - cos * clock * 6.0)),
                f64::from(pen::whole(spot.down - sin * clock * 6.0)),
            );
            if density > dither * 0.95 + 0.1 {
                let colour = match () {
                    () if density > 0.72 => bright,
                    () if density > 0.45 => mid,
                    () => faint,
                };
                pen::dot(onto, spot, colour);
            }
        }
    }
}

pub(super) fn comet<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    scene: &Scene,
) {
    let (sin, cos) = scene.away.sin_cos();
    let clock = scene.clock;
    let [bright, mid, _] = palette::COMET;
    tail(onto, at, scene);
    for index in 0_u8..6 {
        let part = (clock * 0.3 + f64::from(index) / 6.0) % 1.0;
        let side = f64::from(index.saturating_mul(5) % 9) - 4.0;
        pen::dot(
            onto,
            at.moved(
                cos * part * 42.0 - sin * side,
                sin * part * 42.0 + cos * side,
            ),
            mid,
        );
    }
    stone(onto, sprites, at, (5, 9), clock * 0.8);
    for side in -4_i8..5 {
        let side = f64::from(side);
        pen::dot(
            onto,
            at.moved(-cos * 6.0 - sin * side, -sin * 6.0 + cos * side),
            bright,
        );
    }
}
