//! The globes: a sphere with a skin, spun through 60 cached frames.

use std::f64::consts::{PI, TAU};

use super::{Body, frame};
use crate::palette::{self, Colour};
use crate::pen::{self, Point};
use crate::surface::{Sprite, SpriteKey, Sprites, Surface};

const FRAMES: u8 = 60;

/// Which sphere of a body, and how big.
#[derive(Clone, Copy)]
struct Globe {
    body: Body,
    part: u8,
    radius: u8,
}

/// The four shades of a skin at a longitude and latitude.
type Skin = fn(f64, f64) -> [Colour; 4];

fn sprite(sprites: &mut Sprites, globe: Globe, coat: Skin, spin: f64) -> Sprite {
    let step = frame(spin, FRAMES);
    let key = SpriteKey::Globe {
        body: globe.body,
        part: globe.part,
        frame: step,
    };
    sprites.get_or(key, || {
        let turn = f64::from(step) / f64::from(FRAMES) * TAU;
        pen::tile(48, |image, middle| {
            pen::ball(image, middle, globe.radius, |nx, ny, nz| {
                coat(nx.atan2(nz) - turn, ny.clamp(-1.0, 1.0).asin())
            });
        })
    })
}

fn orb<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    (globe, coat): (Globe, Skin),
    spin: f64,
) {
    let drawn = sprite(sprites, globe, coat, spin);
    pen::stamp(onto, &drawn, at);
}

/// A body that is one globe and nothing else.
pub(super) fn plain<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    body: Body,
    at: Point,
    clock: f64,
) {
    let skin: Skin = match body {
        Body::CheckQueue => giant,
        Body::Format => bands,
        Body::Build => city,
        Body::Icebox => ice,
        Body::Review => storm,
        Body::Ci => rust,
        Body::HumanReview
        | Body::Plan
        | Body::Implement
        | Body::Lint
        | Body::Typecheck
        | Body::Test
        | Body::Other
        | Body::PullRequest
        | Body::AiReview
        | Body::Merge => living,
    };
    let globe = Globe {
        body,
        part: 0,
        radius: body.radius(),
    };
    orb(onto, sprites, at, (globe, skin), clock * 1.1);
}

/// Two small worlds circling each other.
pub(super) fn twins<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    let angle = clock * 0.28;
    let (across, down) = (angle.cos() * 9.0, angle.sin() * 4.0);
    let body = Body::Typecheck;
    let (sea, sand): (Skin, Skin) = (twin_sea, twin_sand);
    let big = (
        Globe {
            body,
            part: 0,
            radius: 8,
        },
        sea,
    );
    let little = (
        Globe {
            body,
            part: 1,
            radius: 5,
        },
        sand,
    );
    let big = (big, at.moved(-across * 0.55, -down * 0.55), clock * 1.5);
    let little = (little, at.moved(across, down), -clock * 2.0);
    let order = if down < 0.0 {
        [little, big]
    } else {
        [big, little]
    };
    for (globe, spot, spin) in order {
        orb(onto, sprites, spot, globe, spin);
    }
}

/// The tilted ring of the pull request world.
pub(super) fn hooped<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    let hoop = |onto: &mut S, colours: [Colour; 3], front: bool| {
        for (reach, colour) in [19.0, 17.0, 16.0].into_iter().zip(colours) {
            tilted(onto, at, reach, front, colour);
        }
    };
    hoop(onto, palette::HOOP_BACK, false);
    let globe = Globe {
        body: Body::PullRequest,
        part: 0,
        radius: 10,
    };
    orb(onto, sprites, at, (globe, teal), clock * 1.2);
    hoop(onto, palette::HOOP_FRONT, true);
}

/// Half of a flat ring leaning across the globe.
fn tilted<S: Surface + ?Sized>(onto: &mut S, at: Point, reach: f64, front: bool, colour: Colour) {
    let (sin, cos) = (-1.05_f64).sin_cos();
    let steps = reach * 7.0;
    let start = if front { 0.0 } else { PI };
    for step in 0..pen::count(steps.ceil()) {
        let angle = f64::from(step) / steps * PI + start;
        let (across, down) = (angle.cos() * reach, angle.sin() * reach * 0.27);
        pen::dot(
            onto,
            at.moved(across * cos - down * sin, across * sin + down * cos),
            colour,
        );
    }
}

/// The AI reviewer's star, glowing behind a lattice.
pub(super) fn caged<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    at: Point,
    clock: f64,
) {
    let body = Body::AiReview;
    let radius = f64::from(body.radius());
    let glow = radius + 3.0 + (clock * 2.0).sin() * 0.8;
    for (col, row) in (-18_i8..=18).flat_map(|row| (-18_i8..=18).map(move |col| (col, row))) {
        let (col, row) = (f64::from(col), f64::from(row));
        let from = col.hypot(row);
        if from > radius && (glow + 2.0 - from) / 5.0 > pen::bayer(col + 32.0, row + 32.0) {
            pen::dot(onto, at.moved(col, row), palette::CAGE_GLOW);
        }
    }
    let globe = Globe {
        body,
        part: 0,
        radius: body.radius(),
    };
    orb(onto, sprites, at, (globe, cage), clock * 1.1);
}

/// Swirls over the whole globe.
fn swirl(lon: f64, lat: f64) -> f64 {
    (lon * 2.0 + 1.0).sin() * (lat * 3.0).cos()
        + 0.6 * (lon * 3.0 - lat * 4.0).sin()
        + 0.4 * (lon + lat * 7.0).cos()
}

/// Fine breakup over the whole globe.
fn crackle(lon: f64, lat: f64) -> f64 {
    (lon * 5.0 + lat * 6.0 + 2.0).sin()
        + (lon * 7.0 - lat * 9.0).sin()
        + 0.6 * (lon * 3.0 + lat * 13.0).cos()
}

const fn pick(holds: bool, then: [Colour; 4], or: [Colour; 4]) -> [Colour; 4] {
    if holds { then } else { or }
}

fn giant(lon: f64, lat: f64) -> [Colour; 4] {
    let band = (lat * 9.0 + 0.25 * (lon * 3.0).sin()).sin() > 0.25;
    pick(band, palette::GIANT_BAND, palette::GIANT_BELT)
}

fn twin_sea(lon: f64, lat: f64) -> [Colour; 4] {
    pick(
        swirl(lon, lat + 1.0) > 0.55,
        palette::TWIN_CLOUD,
        palette::TWIN_SEA,
    )
}

fn twin_sand(lon: f64, lat: f64) -> [Colour; 4] {
    pick(
        swirl(lon, lat) > 0.3,
        palette::TWIN_SAND,
        palette::TWIN_CLAY,
    )
}

fn bands(_: f64, lat: f64) -> [Colour; 4] {
    let odd = ((lat + 2.0) * 4.2).floor().rem_euclid(2.0) >= 1.0;
    pick(odd, palette::FORMAT_LILAC, palette::FORMAT_PALE)
}

fn city(lon: f64, lat: f64) -> [Colour; 4] {
    let lit = (lon * 14.0).sin() > 0.2 && (lat * 17.0).sin() > 0.1 && swirl(lon, lat) > -0.5;
    pick(lit, palette::CITY_LIT, palette::CITY_DARK)
}

fn ice(lon: f64, lat: f64) -> [Colour; 4] {
    pick(
        crackle(lon, lat).abs() < 0.35,
        palette::ICE_CRACK,
        palette::ICE_SHEET,
    )
}

fn storm(lon: f64, lat: f64) -> [Colour; 4] {
    let across = ((lon + PI * 3.0) % TAU - PI) * lat.cos() * 0.9;
    let from_eye = across.hypot((lat - 0.15) * 1.5);
    match () {
        () if from_eye < 0.3 => palette::EYE_CORE,
        () if from_eye < 0.55 => palette::EYE_WALL,
        () => pick(
            (lat * 10.0 + 0.3 * (lon * 4.0).sin()).sin() > 0.0,
            palette::STORM_DARK,
            palette::STORM_LIGHT,
        ),
    }
}

fn teal(lon: f64, lat: f64) -> [Colour; 4] {
    let band = lat * 0.5 + lon.sin() * 0.5;
    pick(
        (band * 9.0).sin() > 0.1,
        palette::TEAL_LIGHT,
        palette::TEAL_DARK,
    )
}

fn rust(lon: f64, lat: f64) -> [Colour; 4] {
    pick(crackle(lon, lat) > 0.7, palette::RUST_DARK, palette::RUST)
}

fn cage(lon: f64, lat: f64) -> [Colour; 4] {
    let along = lon * 9.0 / PI + 36.0;
    let down = lat * 5.0 + 20.0;
    let offset = if down.floor().rem_euclid(2.0) >= 1.0 {
        along + 0.5
    } else {
        along
    };
    let cell = offset.floor() * 7.0 + down.floor() * 13.0;
    let bar = (offset % 1.0 - 0.5).abs() > 0.36 || (down % 1.0 - 0.5).abs() > 0.36;
    match () {
        () if bar => palette::CAGE_BAR,
        () => pick(
            cell.rem_euclid(18.0) % 9.0 < 2.0,
            palette::CAGE_LIT,
            palette::CAGE_CELL,
        ),
    }
}

fn living(lon: f64, lat: f64) -> [Colour; 4] {
    let cloud =
        (lon * 3.0 + lat * 9.0).sin() + (lon * 5.0 - lat * 4.0).sin() > 1.45 || lat.abs() > 1.25;
    let town = (lon * 40.0).sin() * (lat * 37.0).sin() > 0.6;
    let [light, mid, dark] = palette::LAND;
    let low = if town {
        palette::AMBER
    } else {
        palette::FOREST
    };
    match () {
        () if cloud => palette::CLOUD,
        () => pick(
            swirl(lon, lat) > 0.35,
            [light, mid, dark, low],
            palette::OCEAN,
        ),
    }
}
