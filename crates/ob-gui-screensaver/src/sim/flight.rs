//! How a craft steers: toward its seat, along with its body, round bodies and clear of other craft.

use std::f64::consts::{PI, TAU};

use crate::body::Body;
use crate::pen::Point;

/// What one craft steers by.
#[derive(Clone, Copy, Debug)]
pub(super) struct Helm {
    pub(super) at: Point,
    pub(super) velocity: Point,
    pub(super) goal: Point,
    /// How the goal itself moves.
    pub(super) drift: Point,
    pub(super) load: f64,
    pub(super) kind: Kind,
    pub(super) arrived: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Ship,
    Escort,
    Mother,
}

/// Another craft to stay clear of.
#[derive(Clone, Copy, Debug)]
pub(super) struct Neighbour {
    pub(super) at: Point,
    pub(super) mother: bool,
}

fn apart(from: Point, to: Point) -> (Point, f64) {
    let gap = Point::new(from.across - to.across, from.down - to.down);
    let distance = gap.across.hypot(gap.down);
    (gap, if distance > 0.0 { distance } else { 1.0 })
}

pub(super) fn distance(from: Point, to: Point) -> f64 {
    (from.across - to.across).hypot(from.down - to.down)
}

/// `wish` pushed off a craft that is too close.
fn part(wish: Point, at: Point, other: Neighbour, big: bool) -> Point {
    let (away, gap) = apart(at, other.at);
    let limit = if big || other.mother { 22.0 } else { 13.0 };
    if gap >= limit {
        return wish;
    }
    let push = (limit - gap) * 0.5 / gap;
    wish.moved(away.across * push, away.down * push)
}

/// `wish` bent round a body in the way, to the side it already leans.
fn round(wish: Point, at: Point, (body, centre): (Body, Point), big: bool) -> Point {
    let (away, gap) = apart(at, centre);
    let clearance = match (body, big) {
        (Body::Merge, true) => 40.0,
        (Body::Merge, false) => 25.0,
        (_, true) => f64::from(body.radius()) + 22.0,
        (_, false) => f64::from(body.radius()) + 12.0,
    };
    if gap >= clearance {
        return wish;
    }
    let force = (clearance - gap) * 1.3 / gap;
    let side = if away.across * wish.down - away.down * wish.across > 0.0 {
        0.7
    } else {
        -0.7
    };
    wish.moved(
        (away.across - away.down * side) * force,
        (away.down + away.across * side) * force,
    )
}

/// The velocity `dt` seconds on.
pub(super) fn steer(
    helm: &Helm,
    neighbours: impl Iterator<Item = Neighbour>,
    bodies: impl Iterator<Item = (Body, Point)>,
    dt: f64,
) -> Point {
    let (gap, far) = (
        Point::new(
            helm.goal.across - helm.at.across,
            helm.goal.down - helm.at.down,
        ),
        distance(helm.goal, helm.at),
    );
    let pace = match helm.kind {
        Kind::Mother => 0.7,
        Kind::Escort => 1.8,
        Kind::Ship => 1.0,
    };
    let speed = (pace * (12.0 + helm.load * 0.26)).min(far * 0.45);
    // a curve in, not a straight line
    let swerve = if helm.arrived {
        0.0
    } else {
        0.32 * (far / 90.0).min(1.0)
    };
    let wish = if far > 0.0 {
        Point::new(
            (gap.across - gap.down * swerve) / far * speed,
            (gap.down + gap.across * swerve) / far * speed,
        )
    } else {
        Point::default()
    };
    let big = helm.kind == Kind::Mother;
    let wish = neighbours.fold(wish, |wish, other| part(wish, helm.at, other, big));
    let wish = bodies.fold(wish, |wish, (body, at)| {
        round(wish, helm.at, (body, at), big)
    });
    let ease = (dt * 1.1).min(1.0);
    helm.velocity.moved(
        (wish.across + helm.drift.across - helm.velocity.across) * ease,
        (wish.down + helm.drift.down - helm.velocity.down) * ease,
    )
}

/// `from` turned toward `to` the short way, by `share` of the difference.
pub(super) fn turn(from: f64, to: f64, share: f64) -> f64 {
    from + ((to - from + PI).rem_euclid(TAU) - PI) * share.min(1.0)
}
