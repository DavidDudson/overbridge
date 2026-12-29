//! What a craft does while it is where it belongs, and the marks of what is wrong with it.

use std::f64::consts::TAU;

use crate::body::Body;
use crate::effect::{self, Mark};
use crate::fleet::Status;
use crate::font;
use crate::palette;
use crate::pen::{self, Point, Ring};
use crate::surface::{Area, Ink, Sprites, Surface};

use super::flight::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Idle {
    Beam,
    Drone,
    Crew,
    Ping,
    Astro,
    Scan,
    Sleep,
    Flare,
    Fuel,
    Frozen,
    /// Mergeable: a slow loop now and then.
    Victory,
}

/// What the animation and marks of a craft are picked by.
#[derive(Clone, Copy, Debug)]
pub(super) struct Doing {
    pub(super) status: Status,
    pub(super) body: Body,
    pub(super) kind: Kind,
    pub(super) mergeable: bool,
    pub(super) problems: u64,
}

impl Doing {
    pub(super) const fn idle(self) -> Option<Idle> {
        if matches!(self.kind, Kind::Mother) {
            return None;
        }
        // an escort keeps its formation rather than work a body
        let ship = matches!(self.kind, Kind::Ship);
        match self.status {
            Status::NeedsYou => Some(Idle::Flare),
            Status::Iceboxed => Some(Idle::Frozen),
            Status::Fixing => Some(Idle::Crew),
            Status::Conflict if self.problems > 0 => Some(Idle::Crew),
            Status::OutOfUsage => Some(Idle::Fuel),
            Status::Idle | Status::Waiting | Status::Working if self.mergeable => {
                Some(Idle::Victory)
            }
            Status::Idle => Some(Idle::Sleep),
            Status::Waiting if ship && matches!(self.body, Body::AiReview | Body::HumanReview) => {
                Some(Idle::Ping)
            }
            Status::Working if ship => at_work(self.body),
            Status::Merged
            | Status::Closed
            | Status::Blocked
            | Status::Conflict
            | Status::Failing
            | Status::Waiting
            | Status::Working => None,
        }
    }

    pub(super) const fn mark(self) -> Option<Mark> {
        match self.status {
            Status::NeedsYou => Some(Mark::Question),
            Status::Failing => Some(Mark::Failing),
            Status::Conflict => Some(Mark::Conflict),
            Status::Merged
            | Status::Closed
            | Status::Iceboxed
            | Status::Blocked
            | Status::Fixing
            | Status::OutOfUsage
            | Status::Waiting
            | Status::Working
            | Status::Idle => None,
        }
    }
}

/// What a working craft does at a body.
const fn at_work(body: Body) -> Option<Idle> {
    match body {
        Body::Plan => Some(Idle::Scan),
        Body::Implement => Some(Idle::Drone),
        Body::Review => Some(Idle::Astro),
        Body::Lint | Body::Typecheck | Body::Format | Body::Test | Body::Build | Body::Other => {
            Some(Idle::Beam)
        }
        Body::CheckQueue
        | Body::Icebox
        | Body::PullRequest
        | Body::Ci
        | Body::AiReview
        | Body::HumanReview
        | Body::Merge => None,
    }
}

/// Where and when an animation is drawn.
#[derive(Clone, Copy, Debug)]
pub(super) struct Around {
    pub(super) at: Point,
    /// The craft's heading.
    pub(super) angle: f64,
    /// The body the craft works on.
    pub(super) body: Point,
    pub(super) radius: f64,
    pub(super) clock: f64,
    pub(super) phase: f64,
    pub(super) problems: u64,
}

/// Where a victory loop has a craft, and how it is turned, a fifth of the time.
pub(super) fn victory(at: Point, angle: f64, clock: f64, phase: f64) -> (Point, f64) {
    let part = (clock * 0.09 + phase) % 1.0;
    if part >= 0.22 {
        return (at, angle);
    }
    let turn = part / 0.22 * TAU;
    let (sin, cos) = angle.sin_cos();
    let (along, up) = (turn.sin() * 9.0, -(1.0 - turn.cos()) * 9.0);
    (
        at.moved(along * cos - up * sin, along * sin + up * cos),
        angle - turn,
    )
}

fn glaze<S: Surface + ?Sized>(onto: &mut S, at: Point, size: (u32, u32)) {
    let area = Area {
        left: pen::whole(at.across),
        top: pen::whole(at.down),
        width: size.0,
        height: size.1,
    };
    let ink = Ink {
        colour: palette::DEEP_ICE,
        alpha: 102,
    };
    onto.rect(area, ink);
}

impl Around {
    pub(super) fn draw<S: Surface + ?Sized>(self, onto: &mut S, sprites: &mut Sprites, idle: Idle) {
        let toward = (self.body.down - self.at.down).atan2(self.body.across - self.at.across);
        match idle {
            Idle::Beam => self.beam(onto, toward),
            Idle::Drone => self.drone(onto, 0, 1),
            Idle::Crew => {
                let crew = u32::try_from(self.problems.clamp(1, 6)).unwrap_or(1);
                for index in 0..crew {
                    self.drone(onto, index, crew);
                }
            }
            Idle::Ping => self.ping(onto, toward),
            Idle::Astro => self.astro(onto),
            Idle::Scan => self.scan(onto),
            Idle::Sleep => self.sleep(onto, sprites),
            Idle::Flare => self.flare(onto),
            Idle::Fuel => self.fuel(onto),
            Idle::Frozen => self.frozen(onto),
            // the loop is the craft's own movement
            Idle::Victory => {}
        }
    }

    /// Three motes running along a beam to the body.
    fn beam<S: Surface + ?Sized>(self, onto: &mut S, toward: f64) {
        let gap = (self.body.across - self.at.across).hypot(self.body.down - self.at.down);
        let reach = (gap - self.radius - 9.0).max(0.0);
        for index in 0_u8..3 {
            let part = (self.clock * 1.1 + f64::from(index) / 3.0) % 1.0;
            let colour = if index == 0 {
                palette::SKY_BLUE
            } else {
                palette::BLUE
            };
            pen::dot(onto, self.at.toward(toward, 9.0 + part * reach), colour);
        }
    }

    /// The `index`th of `crew` repair drones, welding now and then.
    fn drone<S: Surface + ?Sized>(self, onto: &mut S, index: u32, crew: u32) {
        let number = f64::from(index);
        let turn = self.clock * 0.7 + self.phase + number / f64::from(crew) * TAU;
        let (sin, cos) = turn.sin_cos();
        let spot = self.at.moved(cos * 12.0, sin * 9.0);
        let welding = (self.clock * 1.3 + self.phase + number * 0.37) % 1.0 < 0.55;
        pen::block(onto, spot.moved(-2.0, -2.0), (5, 5), palette::BLACK);
        pen::block(onto, spot.moved(-1.0, -1.0), (3, 2), palette::WHITE);
        pen::block(onto, spot.moved(-1.0, 1.0), (3, 1), palette::GREY);
        let lamp = if welding {
            palette::AMBER
        } else {
            palette::BLUE
        };
        pen::dot(onto, spot, lamp);
        if !welding {
            return;
        }
        let weld = self.at.moved(cos * 6.0, sin * 4.0);
        pen::line(onto, spot, weld, palette::ORANGE);
        let spark = if pen::whole(self.clock * 20.0).rem_euclid(2) == 0 {
            palette::AMBER
        } else {
            palette::PURE_WHITE
        };
        pen::block(onto, weld, (2, 2), spark);
        let jitter = (self.clock * 40.0 + number).sin() * 2.0;
        let rise = -1.0 - (self.clock * 9.0) % 3.0;
        pen::dot(onto, weld.moved(jitter, rise), palette::AMBER);
    }

    /// An arc of signal going out toward the body.
    fn ping<S: Surface + ?Sized>(self, onto: &mut S, toward: f64) {
        let part = (self.clock * 0.16 + self.phase) % 1.0;
        if part >= 0.3 {
            return;
        }
        let colour = if part < 0.15 {
            palette::GREY
        } else {
            palette::FAINT
        };
        for step in -4_i8..=4 {
            let angle = toward + f64::from(step) * 0.13;
            pen::dot(onto, self.at.toward(angle, 8.0 + part * 50.0), colour);
        }
    }

    /// A crew member on a tether.
    fn astro<S: Surface + ?Sized>(self, onto: &mut S) {
        let turn = (self.clock * 0.3 + self.phase).sin() * 1.1 - 1.2;
        let (sin, cos) = turn.sin_cos();
        let walker = self.at.moved(cos * 13.0, sin * 11.0);
        for step in 0_u8..=12 {
            let part = f64::from(step) / 12.0;
            let at = Point::new(
                self.at.across + (walker.across - self.at.across) * part,
                self.at.down + (walker.down - self.at.down) * part + (part * 3.1).sin() * 2.5,
            );
            pen::dot(onto, at, palette::FAINT);
        }
        pen::block(onto, walker.moved(-2.0, -2.0), (5, 6), palette::BLACK);
        pen::block(onto, walker.moved(-1.0, -1.0), (3, 3), palette::WHITE);
        pen::block(onto, walker, (2, 1), palette::BLUE);
        pen::dot(onto, walker.moved(-1.0, 2.0), palette::GREY);
        pen::dot(onto, walker.moved(1.0, 2.0), palette::GREY);
    }

    /// A sweep looking for a route.
    fn scan<S: Surface + ?Sized>(self, onto: &mut S) {
        let sweep = self.angle + (self.clock * 0.8 + self.phase).sin() * 0.5;
        let edges = [-0.3, 0.3]
            .into_iter()
            .flat_map(|edge| (9_u8..20).step_by(2).map(move |reach| (edge, reach)));
        for (edge, reach) in edges {
            let colour = if reach < 14 {
                palette::BLUE
            } else {
                palette::FAINT
            };
            pen::dot(onto, self.at.toward(sweep + edge, f64::from(reach)), colour);
        }
        let reach = 10.0 + (self.clock * 8.0) % 10.0;
        for step in -3_i8..=3 {
            let angle = sweep + f64::from(step) * 0.09;
            pen::dot(onto, self.at.toward(angle, reach), palette::SKY_BLUE);
        }
    }

    fn sleep<S: Surface + ?Sized>(self, onto: &mut S, sprites: &mut Sprites) {
        for index in 0_u8..3 {
            let part = (self.clock * 0.22 + f64::from(index) / 3.0) % 1.0;
            let colour = if part < 0.65 {
                palette::GREY
            } else {
                palette::FAINT
            };
            let at = self.at.moved(5.0 + part * 8.0, -8.0 - part * 13.0);
            font::write_centred(onto, sprites, "Z", at, colour);
        }
    }

    /// Rings that pulse until someone answers.
    fn flare<S: Surface + ?Sized>(self, onto: &mut S) {
        let part = (self.clock * 0.45 + self.phase) % 1.0;
        if part >= 0.7 {
            return;
        }
        let colour = if part < 0.35 {
            palette::AMBER
        } else {
            palette::EMBER
        };
        let radius = 8.0 + part * 14.0;
        Ring::new(radius, radius).draw(onto, self.at, colour);
    }

    /// A tank filling up, with its hose.
    fn fuel<S: Surface + ?Sized>(self, onto: &mut S) {
        let tank = self.at.moved(-17.0, 3.0);
        pen::block(onto, tank.moved(-5.0, -6.0), (8, 12), palette::BLACK);
        pen::block(onto, tank.moved(-4.0, -5.0), (6, 10), palette::GREY);
        pen::block(onto, tank.moved(-4.0, -5.0), (6, 1), palette::WHITE);
        let level = pen::whole(((self.clock * 1.2 + self.phase) % 5.0).floor());
        for bar in 0_u8..4 {
            let colour = if i32::from(bar) < level {
                palette::GREEN
            } else {
                palette::DIM
            };
            let at = tank.moved(-3.0, 2.0 - f64::from(bar) * 2.0);
            pen::block(onto, at, (4, 1), colour);
        }
        for step in 0_u8..=10 {
            let along = f64::from(step);
            let flow = pen::whole(along - self.clock * 9.0 + 1000.0).rem_euclid(4);
            let colour = if flow == 0 {
                palette::AMBER
            } else {
                palette::FAINT
            };
            let at = tank.moved(2.0 + along, (along / 10.0 * 3.1).sin() * 4.0);
            pen::dot(onto, at, colour);
        }
    }

    /// Cased in ice, with a glint.
    fn frozen<S: Surface + ?Sized>(self, onto: &mut S) {
        let at = self.at;
        glaze(onto, at.moved(-9.0, -7.0), (18, 14));
        pen::block(onto, at.moved(-8.0, -8.0), (16, 1), palette::ICE);
        pen::block(onto, at.moved(-10.0, -6.0), (1, 12), palette::ICE);
        pen::dot(onto, at.moved(-9.0, -7.0), palette::ICE);
        pen::dot(onto, at.moved(8.0, -7.0), palette::DEEP_ICE);
        pen::block(onto, at.moved(-8.0, 7.0), (16, 1), palette::DEEP_ICE);
        pen::block(onto, at.moved(9.0, -6.0), (1, 12), palette::DEEP_ICE);
        pen::block(onto, at.moved(-6.0, -5.0), (3, 1), palette::WHITE);
        pen::block(onto, at.moved(-6.0, -4.0), (1, 2), palette::WHITE);
        let glint = (self.clock * 0.5 + self.phase) % 1.0;
        if glint < 0.3 {
            pen::dot(onto, at.moved(4.0, 3.0), palette::WHITE);
        }
        if glint < 0.15 {
            pen::block(onto, at.moved(3.0, 3.0), (3, 1), palette::ICE);
            pen::block(onto, at.moved(4.0, 2.0), (1, 3), palette::ICE);
        }
    }

    /// The bubble and arcs of what is wrong, `above` pixels over the craft.
    pub(super) fn mark<S: Surface + ?Sized>(self, onto: &mut S, mark: Mark, above: f64) {
        let bob = match mark {
            Mark::Failing => 0.0,
            Mark::Question | Mark::Conflict => (self.clock * 3.0).sin() * 0.8,
        };
        if mark == Mark::Conflict {
            effect::arcs(onto, self.at, self.clock);
        }
        effect::bubble(onto, self.at.moved(0.0, bob - above), mark);
    }
}
