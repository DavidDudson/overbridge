//! The ships: one alien race per armada, else per repo, as a small scout or a large mother ship.

mod hull;
mod race;

use std::f64::consts::TAU;

use crate::palette::{self, Colour};
use crate::pen::{self, Point};
use crate::surface::{Image, Sprite, SpriteKey, Sprites, Surface};

pub use race::Race;

/// Where a mother ship's legs, claws or tentacles are in their cycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Stride {
    Back,
    #[default]
    Rest,
    Fore,
}

impl Stride {
    const fn gait(self) -> f64 {
        match self {
            Self::Back => -1.0,
            Self::Rest => 0.0,
            Self::Fore => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hull {
    Scout,
    Mother(Stride),
}

/// What a hull pixel is made of; the race gives it a colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tone {
    #[default]
    Clear,
    Main,
    Second,
    Dark,
    Deep,
    Light,
    Accent,
    State,
    Glass,
    CargoGreen,
    CargoGold,
}

impl Tone {
    const fn of(letter: char) -> Self {
        match letter {
            'w' => Self::Main,
            'g' => Self::Second,
            'd' => Self::Dark,
            'h' => Self::Deep,
            'a' => Self::State,
            'c' => Self::Glass,
            _ => Self::Clear,
        }
    }

    const fn colour(self, hull: Hull, tones: &[Colour; 6], light: Colour) -> Option<Colour> {
        let [main, second, dark, deep, pale, accent] = *tones;
        let [green, gold] = palette::CARGO;
        let glass = match hull {
            Hull::Scout => palette::BLACK,
            Hull::Mother(_) => palette::MOTHER_GLASS,
        };
        match self {
            Self::Clear => None,
            Self::Main => Some(main),
            Self::Second => Some(second),
            Self::Dark => Some(dark),
            Self::Deep => Some(deep),
            Self::Light => Some(pale),
            Self::Accent => Some(accent),
            Self::State => Some(light),
            Self::Glass => Some(glass),
            Self::CargoGreen => Some(green),
            Self::CargoGold => Some(gold),
        }
    }
}

/// A top-down grid of tones, keel row in the middle.
#[derive(Debug)]
struct Grid {
    wide: usize,
    cells: Vec<Tone>,
}

impl Grid {
    /// Mirror a top half, outermost row first, about its last row.
    fn mirrored(half: &[Vec<Tone>]) -> Self {
        let wide = half.first().map_or(0, Vec::len);
        let cells = half
            .iter()
            .chain(half.iter().rev().skip(1))
            .flatten()
            .copied()
            .collect();
        Self { wide, cells }
    }

    fn high(&self) -> usize {
        self.cells.len().checked_div(self.wide).unwrap_or(0)
    }

    fn at(&self, col: Option<usize>, row: Option<usize>) -> Tone {
        col.zip(row)
            .filter(|(col, _)| *col < self.wide)
            .and_then(|(col, row)| {
                self.cells
                    .get(row.checked_mul(self.wide)?.checked_add(col)?)
            })
            .copied()
            .unwrap_or_default()
    }

    /// Twice the size, with the corners of diagonals filled in.
    fn doubled(&self) -> Self {
        let cells = (0..self.high())
            .flat_map(|row| {
                let (upper, lower): (Vec<_>, Vec<_>) =
                    (0..self.wide).map(|col| self.quarters(col, row)).unzip();
                upper.into_iter().chain(lower).flatten()
            })
            .collect();
        Self {
            wide: self.wide.saturating_mul(2),
            cells,
        }
    }

    /// The top and bottom pairs one cell doubles into.
    fn quarters(&self, col: usize, row: usize) -> ([Tone; 2], [Tone; 2]) {
        let here = self.at(Some(col), Some(row));
        let above = self.at(Some(col), row.checked_sub(1));
        let right = self.at(col.checked_add(1), Some(row));
        let left = self.at(col.checked_sub(1), Some(row));
        let below = self.at(Some(col), row.checked_add(1));
        let corner = |side: Tone, fits: bool| if fits { side } else { here };
        (
            [
                corner(above, left == above && left != below && above != right),
                corner(right, above == right && above != left && right != below),
            ],
            [
                corner(left, below == left && below != right && left != above),
                corner(below, right == below && right != above && below != left),
            ],
        )
    }
}

fn grid(race: Race, hull: Hull) -> Grid {
    let half: Vec<Vec<Tone>> = match hull {
        Hull::Scout => race
            .scout()
            .iter()
            .map(|row| row.chars().map(Tone::of).collect())
            .collect(),
        Hull::Mother(stride) => mother(race, stride.gait()),
    };
    Grid::mirrored(&half)
}

/// How large a mother ship is drawn, against the size her shape, engines and lights are written in.
const MOTHER_SCALE: f64 = 2.0 / 3.0;

/// The top half of a mother ship, outermost row first.
fn mother(race: Race, gait: f64) -> Vec<Vec<Tone>> {
    let (long, beam) = race.size();
    // the shapes are written larger than a mother is drawn: sample them at each drawn cell's middle
    let written = |cell: u8| (f64::from(cell) + 0.5) / MOTHER_SCALE - 0.5;
    let drawn = |cells: u8| {
        u8::try_from(pen::whole((f64::from(cells) * MOTHER_SCALE).round())).unwrap_or(cells)
    };
    let row = |out: u8| {
        (0..drawn(long))
            .map(|along| hull::tone(race, written(along), written(out), gait))
            .collect()
    };
    (0..drawn(beam)).rev().map(row).collect()
}

/// The heading, of 32, nearest an angle.
#[must_use]
pub fn heading(angle: f64) -> u8 {
    u8::try_from(pen::whole(angle / TAU * 32.0).rem_euclid(32)).unwrap_or(0)
}

fn angle_of(heading: u8) -> f64 {
    f64::from(heading) / 32.0 * TAU
}

/// Black for a clear pixel that touches the hull.
fn outline(paint: &impl Fn(i32, i32) -> Option<Colour>, col: i32, row: i32) -> Option<Colour> {
    [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .any(|(across, down): (i32, i32)| {
            paint(col.saturating_add(across), row.saturating_add(down)).is_some()
        })
        .then_some(palette::BLACK)
}

/// Turn the grid to `heading` and outline it.
fn rotated(grid: &Grid, race: Race, hull: Hull, heading: u8, light: Colour) -> Image {
    // Sampled at four cells to a pixel, from a grid doubled twice.
    let fine = grid.doubled().doubled();
    let long = f64::from(u32::try_from(grid.wide).unwrap_or(0));
    let beam = f64::from(u32::try_from(grid.high()).unwrap_or(0));
    let side = pen::count(long.hypot(beam).ceil() + 4.0);
    let middle = f64::from(side / 2);
    let (sin, cos) = angle_of(heading).sin_cos();
    let tones = race.tones();
    let cell = |value: f64| usize::try_from(pen::whole(value.floor())).ok();
    let paint = |col: i32, row: i32| {
        let (across, down) = (f64::from(col) - middle, f64::from(row) - middle);
        let along = across * cos + down * sin;
        let out = -across * sin + down * cos;
        fine.at(
            cell((along + long / 2.0) * 4.0),
            cell((out + beam / 2.0) * 4.0),
        )
        .colour(hull, &tones, light)
    };
    let mut image = Image::new(side, side);
    let reach = i32::try_from(side).unwrap_or(0);
    for (col, row) in (0..reach).flat_map(|row| (0..reach).map(move |col| (col, row))) {
        if let Some(colour) = paint(col, row).or_else(|| outline(&paint, col, row)) {
            pen::dot(
                &mut image,
                Point::new(f64::from(col), f64::from(row)),
                colour,
            );
        }
    }
    image
}

/// The hull of a ship, turned and outlined.
pub fn sprite(sprites: &mut Sprites, race: Race, hull: Hull, heading: u8, light: Colour) -> Sprite {
    let heading = heading % 32;
    let key = SpriteKey::Craft {
        race,
        hull,
        heading,
        light,
    };
    sprites.get_or(key, || {
        rotated(&grid(race, hull), race, hull, heading, light)
    })
}

/// A ship as it is drawn in one frame.
#[derive(Clone, Copy, Debug)]
pub struct Craft<'pods> {
    pub race: Race,
    pub hull: Hull,
    pub at: Point,
    /// Radians, clockwise from nose right.
    pub angle: f64,
    /// Engine load from 0 to 100: length, heat and flicker of the flame. `None` is engines off and lights out.
    pub load: Option<f64>,
    /// The colour of its state light.
    pub light: Colour,
    /// Sets one ship's flicker and lights apart from another's.
    pub phase: f64,
    /// Towed pods, one per extra repo.
    pub pods: &'pods [(Race, Point)],
}

pub fn draw<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    craft: &Craft<'_>,
    clock: f64,
) {
    for &(race, at) in craft.pods {
        pod(onto, race, at, craft.light);
    }
    let heading = heading(craft.angle);
    let angle = angle_of(heading);
    let mother = matches!(craft.hull, Hull::Mother(_));
    if let Some(load) = craft.load {
        let engines = if mother {
            craft.race.mother_engines()
        } else {
            craft.race.engines()
        };
        for (index, &engine) in (0_u8..).zip(engines) {
            let flame = Flame {
                at: aboard(
                    craft.at,
                    angle,
                    engine,
                    if mother { MOTHER_SCALE } else { 1.0 },
                ),
                angle,
                load,
                big: mother,
                seed: craft.phase + f64::from(index),
            };
            flame.draw(onto, clock);
        }
    }
    let hull = sprite(sprites, craft.race, craft.hull, heading, craft.light);
    pen::stamp(onto, &hull, craft.at);
    if mother && craft.load.is_some() {
        running_lights(onto, craft, angle, clock);
    }
}

/// A spot on the hull, given along and out from the middle.
fn aboard(at: Point, angle: f64, (along, out): (i8, i8), scale: f64) -> Point {
    let (sin, cos) = angle.sin_cos();
    let (along, out) = (f64::from(along) * scale, f64::from(out) * scale);
    at.moved(along * cos - out * sin, along * sin + out * cos)
}

fn pod<S: Surface + ?Sized>(onto: &mut S, race: Race, at: Point, light: Colour) {
    let [main, second, ..] = race.tones();
    pen::block(onto, at.moved(-3.0, -3.0), (7, 7), palette::BLACK);
    pen::block(onto, at.moved(-2.0, -2.0), (5, 5), second);
    pen::block(onto, at.moved(-2.0, -2.0), (5, 2), main);
    pen::dot(onto, at, light);
}

fn running_lights<S: Surface + ?Sized>(onto: &mut S, craft: &Craft<'_>, angle: f64, clock: f64) {
    for (index, (along, out)) in (0_u8..).zip(craft.race.lights()) {
        let beat = (clock * 0.55 + f64::from(index) * 0.31 + craft.phase) % 1.0;
        if beat >= 0.16 {
            continue;
        }
        for side in [-1, 1] {
            let at = aboard(
                craft.at,
                angle,
                (along, out.saturating_mul(side)),
                MOTHER_SCALE,
            );
            pen::block(onto, at.moved(-1.0, 0.0), (3, 1), craft.light);
            pen::block(onto, at.moved(0.0, -1.0), (1, 3), craft.light);
            pen::dot(onto, at, palette::PURE_WHITE);
        }
    }
}

#[derive(Debug)]
struct Flame {
    at: Point,
    angle: f64,
    load: f64,
    big: bool,
    seed: f64,
}

impl Flame {
    /// Outer, middle and core colours.
    fn heat(&self) -> [Colour; 3] {
        match self.load {
            load if load < 15.0 => [palette::EMBER, palette::EMBER, palette::DARK_RED],
            load if load < 45.0 => [palette::EMBER, palette::ORANGE, palette::AMBER],
            load if load < 75.0 => [palette::ORANGE, palette::AMBER, palette::WHITE],
            _ => [palette::BLUE, palette::SKY_BLUE, palette::PURE_WHITE],
        }
    }

    fn draw<S: Surface + ?Sized>(&self, onto: &mut S, clock: f64) {
        if self.load < 1.0 {
            return;
        }
        let flicker = 0.82
            + 0.18 * (clock * 23.0 + self.seed).sin()
            + 0.12 * (clock * 41.0 + self.seed * 3.0).sin();
        let length = (2.0 + self.load * 0.14) * if self.big { 1.6 } else { 1.0 } * flicker;
        let girth = if self.big { 2.0 } else { 1.0 } + self.load / 90.0;
        let (sin, cos) = self.angle.sin_cos();
        let [outer, middle, core] = self.heat();
        for step in 0..pen::count(length.ceil()) {
            let step = f64::from(step);
            let part = step / length;
            let wide = girth * (1.0 - part * 0.85);
            let reach = pen::whole(wide.ceil());
            for side in (reach.saturating_neg()..=reach)
                .map(f64::from)
                .filter(|side| *side <= wide)
            {
                let colour = match () {
                    () if side.abs() < wide * 0.45 && part < 0.55 => core,
                    () if part < 0.72 => middle,
                    () => outer,
                };
                let at = self
                    .at
                    .moved(-cos * step - sin * side, -sin * step + cos * side);
                pen::dot(onto, at, colour);
            }
        }
    }
}

/// The alien's face, 14 pixels wide, centred on `at`.
pub fn face<S: Surface + ?Sized>(onto: &mut S, race: Race, at: Point) {
    let tones = race.tones();
    for (down, row) in (0_u8..).zip(race.face()) {
        for (across, letter) in (0_u8..).zip(row.chars()) {
            let Some(colour) = Tone::of(letter).colour(Hull::Scout, &tones, palette::BLACK) else {
                continue;
            };
            let (across, down) = (f64::from(across), f64::from(down) - 6.0);
            pen::dot(onto, at.moved(across - 7.0, down), colour);
            pen::dot(onto, at.moved(6.0 - across, down), colour);
        }
    }
}
