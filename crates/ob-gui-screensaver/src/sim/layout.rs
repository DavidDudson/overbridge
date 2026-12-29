//! Where the design puts the bodies and the craft at them, on a screen of any size.

use std::f64::consts::TAU;

use crate::body::Body;
use crate::font;
use crate::pen::Point;

/// The two orbits: half width, half height, how many places, radians a second, and the first place's angle.
const ORBITS: [(f64, f64, u8, f64, f64); 2] = [
    (264.0, 132.0, 10, 0.006, -2.85),
    (148.0, 63.0, 5, 0.0095, -2.5),
];

/// Seats on a body's first orbit, and on its two together.
pub(super) const INNER: usize = 10;
pub(super) const SEATS: usize = 22;

/// The middle of the system, where the black hole is.
pub(super) fn centre((width, height): (u32, u32)) -> Point {
    Point::new(f64::from(width) / 2.0, f64::from(height) / 2.0 - 5.0)
}

/// The orbit a body is on and its place along it; `None` for the black hole in the middle.
fn place(body: Body) -> Option<(usize, u8)> {
    let index = Body::ALL
        .iter()
        .position(|each| *each == body)
        .and_then(|index| u8::try_from(index).ok())?;
    match body {
        Body::Merge => None,
        Body::Review | Body::PullRequest | Body::Ci | Body::AiReview | Body::HumanReview => {
            Some((1, index.saturating_sub(ORBITS[0].2)))
        }
        Body::Plan
        | Body::Implement
        | Body::CheckQueue
        | Body::Lint
        | Body::Typecheck
        | Body::Format
        | Body::Test
        | Body::Build
        | Body::Other
        | Body::Icebox => Some((0, index)),
    }
}

/// Where a body is, or with `between` the spot halfway to the next, where a mother ship waits.
fn spot(body: Body, clock: f64, size: (u32, u32), between: bool) -> Point {
    let middle = centre(size);
    let Some((orbit, index)) = place(body) else {
        return middle.moved(if between { 86.0 } else { 0.0 }, 0.0);
    };
    let (across, down, places, speed, first) = ORBITS.get(orbit).copied().unwrap_or(ORBITS[0]);
    let half = if between { 0.5 } else { 0.0 };
    let angle = first + (f64::from(index) + half) / f64::from(places) * TAU + clock * speed;
    let (sin, cos) = angle.sin_cos();
    let bulge = match (between, orbit) {
        (false, _) => 0.0,
        (true, 0) => -52.0,
        (true, _) => 46.0,
    };
    middle.moved(
        (cos * across + cos * cos.abs() * bulge) * f64::from(size.0) / 640.0,
        sin * down * f64::from(size.1) / 360.0,
    )
}

pub(super) fn body_at(body: Body, clock: f64, size: (u32, u32)) -> Point {
    spot(body, clock, size, false)
}

pub(super) fn flagship_at(body: Body, clock: f64, size: (u32, u32)) -> Point {
    spot(body, clock, size, true)
}

/// How a body moves, which the craft at it follow.
pub(super) fn drift(body: Body, clock: f64, size: (u32, u32)) -> Point {
    let (now, next) = (body_at(body, clock, size), body_at(body, clock + 1.0, size));
    Point::new(next.across - now.across, next.down - now.down)
}

/// The `rank`th of `ranked` craft on a body's first orbit, or a seat on its second, and the angle round the body.
pub(super) fn seat(
    body: Body,
    slot: usize,
    (rank, ranked): (usize, usize),
    clock: f64,
    size: (u32, u32),
) -> (Point, f64) {
    let outer = slot >= INNER;
    // a quiet body spreads its few craft out
    let (index, seats) = if outer {
        (slot.saturating_sub(INNER), SEATS.saturating_sub(INNER))
    } else {
        (rank, ranked.max(3))
    };
    let number = |value: usize| f64::from(u32::try_from(value).unwrap_or(u32::MAX));
    let turn = clock * 0.045 * if outer { -1.0 } else { 1.0 };
    let angle = -1.25 + number(index) / number(seats) * TAU + turn;
    let (sin, cos) = angle.sin_cos();
    let extra = if outer { 17.0 } else { 0.0 };
    let crowd = (number(seats) - 4.0).clamp(0.0, 6.0);
    let at = body_at(body, clock, size);
    let at = if body == Body::Merge {
        at.moved(cos * (68.0 + extra), sin * (29.0 + extra * 0.6))
    } else {
        let radius = f64::from(body.radius()).max(12.0);
        let label = f64::from(font::width(body.label()));
        let across = radius.max(label / 2.0 - 7.0) + 22.0 + crowd * 0.5 + extra;
        let down = radius + 18.0 + crowd * 0.4 + extra;
        at.moved(cos * across, 3.0 + sin * down)
    };
    // a body near an edge would seat craft off the screen
    let bottom = f64::from(size.1) - 14.0;
    (Point::new(at.across, at.down.min(bottom).max(8.0)), angle)
}
