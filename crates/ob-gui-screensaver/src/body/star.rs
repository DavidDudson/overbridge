//! The bodies that glow: the planning nebula, the sun and the test pulsar.

use std::f64::consts::{PI, TAU};

use super::{Scene, frame};
use crate::palette::{self, Colour};
use crate::pen::{self, Point};
use crate::surface::{Image, SpriteKey, Sprites, Surface};

/// Every pixel within `across` and `down` of the middle, as offsets.
fn around(across: i8, down: i8) -> impl Iterator<Item = (f64, f64)> {
    pen::span(i32::from(down)).flat_map(move |row| {
        pen::span(i32::from(across)).map(move |col| (f64::from(col), f64::from(row)))
    })
}

fn cloud(step: u8) -> Image {
    let drift = f64::from(step) / 48.0 * TAU;
    pen::tile(64, |image, middle| {
        for (col, row) in around(28, 22) {
            let fall = 1.0 - (col / 28.0).hypot(row / 21.0);
            let density = fall * 0.95
                + 0.3 * (col * 0.23 + 1.4 * (row * 0.19 + drift).sin() + 1.0).sin()
                + 0.22 * (row * 0.31 - col * 0.12 + drift).sin()
                - 0.18;
            if fall <= 0.0 || density < pen::bayer(col + 64.0, row + 64.0) * 0.9 + 0.12 {
                continue;
            }
            let hue = (col * 0.13 + row * 0.2 + 2.0).sin()
                + 0.5 * (row * 0.33 - col * 0.05 + drift).sin();
            pen::dot(image, middle.moved(col, row), gas(density, hue));
        }
    })
}

fn gas(density: f64, hue: f64) -> Colour {
    let [bright, deep] = match () {
        () if hue > 0.45 => palette::NEBULA_MID,
        () if hue > -0.4 => palette::NEBULA_HAZE,
        () => palette::NEBULA_ROSE,
    };
    match () {
        () if density > 1.02 => palette::PALE_PURPLE,
        () if density > 0.62 => bright,
        () => deep,
    }
}

pub(super) fn nebula<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    let step = frame(clock * 3.0, 48);
    let key = SpriteKey::Globe {
        body: super::Body::Plan,
        part: 0,
        frame: step,
    };
    pen::stamp(onto, &sprites.get_or(key, || cloud(step)), at);
    let stars = [
        (-9.0, -4.0),
        (6.0, 3.0),
        (2.0, -8.0),
        (-3.0, 6.0),
        (13.0, -3.0),
    ];
    for (index, (across, down)) in (0_u8..).zip(stars) {
        let star = at.moved(across, down);
        pen::dot(onto, star, palette::WHITE);
        if (clock * 1.3 + f64::from(index) * 2.0).sin() > 0.2 {
            pen::block(onto, star.moved(-1.0, 0.0), (3, 1), palette::NEBULA_STAR);
            pen::block(onto, star.moved(0.0, -1.0), (1, 3), palette::NEBULA_STAR);
        }
        pen::dot(onto, star, palette::PURE_WHITE);
    }
}

fn surface_of(step: u8, radius: u8) -> Image {
    let turn = f64::from(step) / 60.0 * TAU;
    let size = f64::from(radius);
    let reach = i8::try_from(radius).unwrap_or(i8::MAX);
    pen::tile(48, |image, middle| {
        for (col, row) in around(reach, reach) {
            let from = col * col + row * row;
            if from > size * size + 10.0 {
                continue;
            }
            let height = (1.0 - from / size / size).max(0.0).sqrt();
            let lon = col.atan2(height * size) - turn;
            let lat = (row / size).clamp(-1.0, 1.0).asin();
            let heat = 0.5
                + height * 0.75
                + 0.22 * (lon * 5.0 + lat * 7.0).sin()
                + 0.2 * (lon * 8.0 - lat * 5.0 + 1.0).sin()
                + 0.15 * (lon * 3.0 + lat * 11.0).sin();
            let level = heat * 3.0 + pen::bayer(col + 32.0, row + 32.0) - 0.2;
            pen::dot(
                image,
                middle.moved(col, row),
                pen::shade(&palette::SUN, level),
            );
        }
    })
}

pub(super) fn sun<S: Surface + ?Sized>(onto: &mut S, sprites: &mut Sprites, at: Point, clock: f64) {
    let body = super::Body::Implement;
    corona(onto, at, f64::from(body.radius()), clock);
    let step = frame(clock * 4.0, 60);
    let key = SpriteKey::Globe {
        body,
        part: 0,
        frame: step,
    };
    pen::stamp(
        onto,
        &sprites.get_or(key, || surface_of(step, body.radius())),
        at,
    );
}

fn corona<S: Surface + ?Sized>(onto: &mut S, at: Point, radius: f64, clock: f64) {
    for index in 0_u8..26 {
        let ray = f64::from(index);
        let angle = ray / 26.0 * TAU + clock * 0.03;
        let flare = if index % 5 == 0 {
            2.5 + 1.5 * (clock * 0.7 + ray).sin()
        } else {
            0.0
        };
        let length = 2.5 + 2.0 * (clock * 1.1 + ray * 2.4).sin() + flare;
        for step in 0..pen::count(length.max(0.0).ceil()) {
            let step = f64::from(step);
            let colour = match () {
                () if step < 1.5 => palette::AMBER,
                () if step < 3.0 => palette::ORANGE,
                () => palette::EMBER,
            };
            let size = if step < 1.0 { 2 } else { 1 };
            pen::block(
                onto,
                at.toward(angle, radius + 1.0 + step),
                (size, size),
                colour,
            );
        }
    }
}

fn beam<S: Surface + ?Sized>(onto: &mut S, at: Point, angle: f64) {
    let (sin, cos) = angle.sin_cos();
    let [near, mid, far] = palette::BEAM;
    for step in 5_u8..25 {
        let reach = f64::from(step);
        for side in pen::span(i32::from(step / 7)) {
            let side = f64::from(side);
            let across = cos * reach - sin * side;
            let down = sin * reach * 0.8 + cos * side;
            let dither = pen::bayer(
                f64::from(pen::whole(at.across + across)),
                f64::from(pen::whole(at.down + down)),
            );
            if 1.15 - reach / 25.0 > dither {
                let colour = match () {
                    () if step < 11 => near,
                    () if step < 18 => mid,
                    () => far,
                };
                pen::dot(onto, at.moved(across, down), colour);
            }
        }
    }
}

/// Two beams sweeping round a pulsing core, faster while tests run.
pub(super) fn pulsar<S: Surface + ?Sized>(onto: &mut S, at: Point, scene: &Scene) {
    let angle = scene.clock * if scene.busy { 1.5 } else { 0.7 };
    beam(onto, at, angle);
    beam(onto, at, angle + PI);
    let halo = 7.0 + (angle * 2.0).cos().max(0.0).powi(6) * 2.0;
    for (col, row) in around(10, 10) {
        let from = col.hypot(row);
        if from < halo + 1.0 && (halo + 1.0 - from) / 4.0 > pen::bayer(col + 32.0, row + 32.0) {
            pen::dot(onto, at.moved(col, row), palette::PULSAR_GLOW);
        }
    }
    pen::ball(onto, at, 4, |_, _, _| palette::PULSAR_CORE);
}
