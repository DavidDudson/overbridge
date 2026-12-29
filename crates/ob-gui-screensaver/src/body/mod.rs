//! The sixteen bodies a craft flies to, one per stage.

mod globe;
mod hole;
mod rock;
mod star;

use std::f64::consts::{PI, TAU};

use crate::palette;
use crate::pen::{self, Point, Ring};
use crate::surface::{Sprites, Surface};

/// A stage's place in the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    Plan,
    Implement,
    CheckQueue,
    Lint,
    Typecheck,
    Format,
    Test,
    Build,
    Other,
    Icebox,
    Review,
    PullRequest,
    Ci,
    AiReview,
    HumanReview,
    Merge,
}

/// What a body shows of the craft at it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scene {
    /// Seconds, for spin and orbit.
    pub clock: f64,
    /// A craft has arrived.
    pub busy: bool,
    /// One of them is failing or being fixed.
    pub failing: bool,
    /// The direction from the middle of the system, which a comet's tail follows.
    pub away: f64,
}

impl Body {
    pub const ALL: [Self; 16] = [
        Self::Plan,
        Self::Implement,
        Self::CheckQueue,
        Self::Lint,
        Self::Typecheck,
        Self::Format,
        Self::Test,
        Self::Build,
        Self::Other,
        Self::Icebox,
        Self::Review,
        Self::PullRequest,
        Self::Ci,
        Self::AiReview,
        Self::HumanReview,
        Self::Merge,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Plan => "PLAN",
            Self::Implement => "IMPLEMENT",
            Self::CheckQueue => "CHECK QUEUE",
            Self::Lint => "LINT",
            Self::Typecheck => "TYPECHECK",
            Self::Format => "FORMAT",
            Self::Test => "TEST",
            Self::Build => "BUILD",
            Self::Other => "OTHER",
            Self::Icebox => "ICEBOX",
            Self::Review => "REVIEW",
            Self::PullRequest => "PULL REQUEST",
            Self::Ci => "CI",
            Self::AiReview => "AI REVIEW",
            Self::HumanReview => "HUMAN REVIEW",
            Self::Merge => "MERGE",
        }
    }

    /// The radius craft keep clear of, and labels sit under.
    #[must_use]
    pub const fn radius(self) -> u8 {
        match self {
            Self::Implement | Self::Merge => 17,
            Self::Plan | Self::CheckQueue => 15,
            Self::Lint | Self::Review | Self::HumanReview => 14,
            Self::Typecheck | Self::Format | Self::Build | Self::AiReview => 13,
            Self::Ci => 12,
            Self::Test | Self::Icebox | Self::PullRequest => 11,
            Self::Other => 9,
        }
    }

    /// Draw the body centred on `at`.
    pub fn draw<S: Surface + ?Sized>(
        self,
        onto: &mut S,
        sprites: &mut Sprites,
        at: Point,
        scene: &Scene,
    ) {
        let at = Point::new(
            f64::from(pen::whole(at.across)),
            f64::from(pen::whole(at.down)),
        );
        let clock = scene.clock;
        match self {
            Self::Plan => star::nebula(onto, sprites, at, clock),
            Self::Implement => star::sun(onto, sprites, at, clock),
            Self::Lint => rock::belt(onto, sprites, at, clock),
            Self::Typecheck => globe::twins(onto, sprites, at, clock),
            Self::Test => star::pulsar(onto, at, scene),
            Self::Other => rock::comet(onto, sprites, at, scene),
            Self::PullRequest => globe::hooped(onto, sprites, at, clock),
            Self::AiReview => globe::caged(onto, sprites, at, clock),
            Self::Merge => hole::draw(onto, sprites, at, clock),
            Self::CheckQueue => ringed(onto, sprites, at, clock),
            Self::Format | Self::Build | Self::Icebox | Self::Review => {
                globe::plain(onto, sprites, self, at, clock);
            }
            Self::Ci => {
                globe::plain(onto, sprites, self, at, clock);
                satellites(onto, self, at, scene);
            }
            Self::HumanReview => mooned(onto, sprites, at, clock),
        }
    }
}

/// A frame of `frames` for a running count.
fn frame(count: f64, frames: u8) -> u8 {
    u8::try_from(pen::whole(count.floor()).rem_euclid(i32::from(frames))).unwrap_or(0)
}

/// The queue's giant, its ring passing behind and then in front.
fn ringed<S: Surface + ?Sized>(onto: &mut S, sprites: &mut Sprites, at: Point, clock: f64) {
    let [bright, dull] = palette::GIANT_RING;
    let arc = |onto: &mut S, sprites: &mut Sprites, from: f64, globe: bool| {
        for (less_across, less_down, colour) in
            [(0.0, 0.0, dull), (2.0, 1.0, bright), (3.0, 1.4, dull)]
        {
            let ring = Ring {
                arc: (from, from + PI),
                ..Ring::new(24.0 - less_across, 7.0 - less_down)
            };
            ring.draw(onto, at, colour);
        }
        if globe {
            globe::plain(onto, sprites, Body::CheckQueue, at, clock);
        }
    };
    arc(onto, sprites, PI, true);
    arc(onto, sprites, 0.0, false);
}

/// The living world and the moon round it.
fn mooned<S: Surface + ?Sized>(onto: &mut S, sprites: &mut Sprites, at: Point, clock: f64) {
    let turn = clock * 0.11;
    let body = Body::HumanReview;
    let across = turn.cos() * (f64::from(body.radius()) + 8.0);
    let down = turn.sin() * 4.0 - 2.0;
    let moon = |onto: &mut S| {
        let spot = at.moved(across, down);
        let spot = Point::new(
            f64::from(pen::whole(spot.across)),
            f64::from(pen::whole(spot.down)),
        );
        pen::ball(onto, spot, 2, |_, _, _| palette::MOON);
    };
    if down < -2.0 {
        moon(onto);
    }
    globe::plain(onto, sprites, body, at, clock);
    if down >= -2.0 {
        moon(onto);
    }
}

/// CI's satellites: dark while idle, blinking while it runs, some red on a failure.
fn satellites<S: Surface + ?Sized>(onto: &mut S, body: Body, at: Point, scene: &Scene) {
    let radius = f64::from(body.radius());
    let beat = pen::whole(scene.clock * 1.5);
    for index in 0_u8..7 {
        let angle = f64::from(index) / 7.0 * TAU + scene.clock * 0.3;
        let (across, down) = (angle.cos() * (radius + 6.0), angle.sin() * 5.0);
        if down < 0.0 && across.abs() < radius {
            continue;
        }
        let lamp = match () {
            () if !scene.busy => palette::FAINT,
            () if scene.failing && index % 3 == 0 => palette::RED,
            () if beat.saturating_add(i32::from(index)).rem_euclid(5) == 0 => palette::BLUE,
            () => palette::GREEN,
        };
        pen::block(
            onto,
            at.moved(across - 1.0, down - 1.0),
            (4, 4),
            palette::BLACK,
        );
        pen::block(onto, at.moved(across, down), (2, 2), lamp);
    }
}
