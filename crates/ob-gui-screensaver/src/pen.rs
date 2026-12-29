//! Strokes over a [`Surface`], in the design's rounding.

use std::f64::consts::TAU;

use crate::palette::Colour;
use crate::surface::{Area, Image, Ink, Sprite, Surface};

/// A spot in art pixels, before rounding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub across: f64,
    pub down: f64,
}

impl Point {
    #[must_use]
    pub const fn new(across: f64, down: f64) -> Self {
        Self { across, down }
    }

    #[must_use]
    pub fn moved(self, across: f64, down: f64) -> Self {
        Self::new(self.across + across, self.down + down)
    }

    /// `distance` pixels away at `angle`, clockwise from the right.
    #[must_use]
    pub fn toward(self, angle: f64, distance: f64) -> Self {
        self.moved(angle.cos() * distance, angle.sin() * distance)
    }
}

/// The nearest whole pixel, halves going up.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "std has no float to int conversion; art coordinates are far inside i32"
)]
pub(crate) fn whole(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// A count of pixels or steps from a non-negative float.
pub(crate) fn count(value: f64) -> u32 {
    u32::try_from(whole(value)).unwrap_or(0)
}

/// The 4 by 4 ordered dither threshold at a pixel.
pub(crate) fn bayer(col: f64, row: f64) -> f64 {
    const ORDER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let cell = |value: f64| usize::try_from(whole(value.trunc()).rem_euclid(4)).unwrap_or(0);
    let index = cell(row).saturating_mul(4).saturating_add(cell(col));
    (f64::from(ORDER.get(index).copied().unwrap_or(0)) + 0.5) / 16.0
}

/// One of `shades`, clamped to the ends.
pub(crate) fn shade<const N: usize>(shades: &[Colour; N], level: f64) -> Colour {
    let index = usize::try_from(whole(level.floor().max(0.0))).unwrap_or(0);
    shades
        .get(index.min(N.saturating_sub(1)))
        .copied()
        .unwrap_or(crate::palette::VOID)
}

pub(crate) fn block<S: Surface + ?Sized>(
    onto: &mut S,
    at: Point,
    (width, height): (u32, u32),
    ink: impl Into<Ink>,
) {
    let area = Area {
        left: whole(at.across),
        top: whole(at.down),
        width,
        height,
    };
    onto.rect(area, ink.into());
}

pub(crate) fn dot<S: Surface + ?Sized>(onto: &mut S, at: Point, colour: Colour) {
    block(onto, at, (1, 1), colour);
}

/// A dot at each offset from `at`.
pub(crate) fn dots<S: Surface + ?Sized>(
    onto: &mut S,
    at: Point,
    offsets: &[(i8, i8)],
    colour: Colour,
) {
    for &(across, down) in offsets {
        dot(onto, at.moved(f64::from(across), f64::from(down)), colour);
    }
}

pub(crate) fn line<S: Surface + ?Sized>(onto: &mut S, from: Point, to: Point, colour: Colour) {
    let (across, down) = (to.across - from.across, to.down - from.down);
    let steps = across.abs().max(down.abs()).ceil().max(1.0);
    for step in 0..=count(steps) {
        let part = f64::from(step) / steps;
        dot(onto, from.moved(across * part, down * part), colour);
    }
}

/// An ellipse, or the arc of it between two angles.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ring {
    pub(crate) across: f64,
    pub(crate) down: f64,
    pub(crate) arc: (f64, f64),
    /// Draw every nth dot.
    pub(crate) every: u32,
}

impl Ring {
    pub(crate) const fn new(across: f64, down: f64) -> Self {
        Self {
            across,
            down,
            arc: (0.0, TAU),
            every: 1,
        }
    }

    pub(crate) fn draw<S: Surface + ?Sized>(self, onto: &mut S, centre: Point, colour: Colour) {
        let steps = (7.0 * self.across.max(self.down)).ceil();
        for step in 0..count(steps) {
            let angle = f64::from(step) / steps * TAU;
            let inside = angle >= self.arc.0 && angle <= self.arc.1;
            if inside && step.checked_rem(self.every) == Some(0) {
                let at = centre.moved(angle.cos() * self.across, angle.sin() * self.down);
                dot(onto, at, colour);
            }
        }
    }
}

/// Every offset up to `reach` either side of the middle.
pub(crate) const fn span(reach: i32) -> std::ops::RangeInclusive<i32> {
    reach.saturating_neg()..=reach
}

/// Every offset of the square reaching that far from its middle, row by row.
pub(crate) fn square(reach: i32) -> impl Iterator<Item = (f64, f64)> {
    span(reach).flat_map(move |row| span(reach).map(move |col| (f64::from(col), f64::from(row))))
}

/// A lit sphere. `skin` gives the four shades, light to dark, at a surface normal.
pub(crate) fn ball<S: Surface + ?Sized>(
    onto: &mut S,
    centre: Point,
    radius: u8,
    skin: impl Fn(f64, f64, f64) -> [Colour; 4],
) {
    let reach = i32::from(radius);
    let size = f64::from(radius);
    for (col, row) in square(reach) {
        if col * col + row * row > size * size + size * 0.7 {
            continue;
        }
        let (nx, ny) = (col / size, row / size);
        let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
        let light = -nx * 0.5 - ny * 0.55 + nz * 0.55;
        let level = (1.0 - (light + 0.35) / 1.3) * 4.0 + bayer(col + 64.0, row + 64.0) - 0.5;
        dot(
            onto,
            centre.moved(col, row),
            shade(&skin(nx, ny, nz), level),
        );
    }
}

/// A square bitmap painted around its middle.
pub(crate) fn tile(size: u32, paint: impl FnOnce(&mut Image, Point)) -> Image {
    let mut image = Image::new(size, size);
    let middle = f64::from(size / 2);
    paint(&mut image, Point::new(middle, middle));
    image
}

/// A bitmap centred on `at`.
pub(crate) fn stamp<S: Surface + ?Sized>(onto: &mut S, sprite: &Sprite, at: Point) {
    let left = whole(at.across).saturating_sub_unsigned(sprite.image.width() / 2);
    let top = whole(at.down).saturating_sub_unsigned(sprite.image.height() / 2);
    onto.sprite(sprite, left, top, u8::MAX);
}
