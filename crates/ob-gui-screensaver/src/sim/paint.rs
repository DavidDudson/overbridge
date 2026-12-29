//! The scene painted back to front.

use std::f64::consts::TAU;

use crate::body::{Body, Scene};
use crate::craft::{self, Craft, Hull, Stride};
use crate::effect::Dithered;
use crate::fleet::Status;
use crate::font;
use crate::palette::{self, Colour};
use crate::pen::{self, Point};
use crate::sky;
use crate::surface::{Sprites, Surface};

use super::flight::Kind;
use super::{Flyer, Motion, Sim, layout};

/// Room a label takes, for keeping others off it.
#[derive(Clone, Copy, Debug)]
struct Label {
    left: f64,
    top: f64,
    width: f64,
}

impl Label {
    fn overlaps(self, other: Self) -> bool {
        self.left < other.left + other.width
            && self.left + self.width > other.left
            && self.top < other.top + 5.0
            && self.top + 5.0 > other.top
    }
}

const fn light(status: Status) -> Colour {
    match status {
        Status::Working | Status::Fixing => palette::SKY_BLUE,
        Status::NeedsYou => palette::AMBER,
        Status::Failing => palette::RED,
        Status::Conflict | Status::Waiting | Status::OutOfUsage => palette::GREY,
        Status::Merged => palette::GREEN,
        Status::Iceboxed => palette::ICE,
        Status::Idle | Status::Blocked | Status::Closed => palette::FAINT,
    }
}

/// Draw the frame.
pub(super) fn frame<S: Surface + ?Sized>(sim: &Sim, onto: &mut S, sprites: &mut Sprites) {
    let (width, height) = sim.size;
    // the whole scene wanders, so nothing burns in
    let wander = match sim.motion {
        Motion::Full => Point::new(
            f64::from(pen::whole((sim.clock / 37.0).sin() * 5.0)),
            f64::from(pen::whole((sim.clock / 29.0).cos() * 3.0)),
        ),
        Motion::Reduced => Point::default(),
    };
    let backdrop = sky::backdrop(sprites, width.saturating_add(24), height.saturating_add(16));
    onto.sprite(
        &backdrop,
        pen::whole(wander.across / 2.0).saturating_sub(12),
        pen::whole(wander.down / 2.0).saturating_sub(8),
        u8::MAX,
    );
    sky::stars(onto, width, height, sim.clock);
    let shift = |at: Point| at.moved(wander.across, wander.down);
    sky::orbits(onto, shift(layout::centre(sim.size)), sim.size, sim.clock);
    let mut labels = bodies(sim, onto, sprites, wander);
    for particle in &sim.particles {
        let colour = if particle.life < 0.5 {
            palette::DIM
        } else {
            palette::SKY_BLUE
        };
        pen::dot(onto, shift(particle.at), colour);
    }
    let mut flyers: Vec<&Flyer> = sim.flyers.iter().filter(|flyer| !flyer.hidden()).collect();
    flyers.sort_by(|one, other| one.at.down.total_cmp(&other.at.down));
    let placed: Vec<(&Flyer, Point)> = flyers
        .into_iter()
        .map(|flyer| (flyer, shift(bobbed(sim, flyer))))
        .collect();
    for &(flyer, at) in &placed {
        draw_craft(sim, onto, sprites, flyer, at);
    }
    body_labels(sim, onto, sprites, wander);
    for (flyer, at) in placed {
        // a mother's name stands for the craft round her
        if flyer.kind() != Kind::Escort {
            tag(onto, sprites, &mut labels, flyer, at);
        }
    }
}

/// Draw the bodies, and give the room their labels take.
fn bodies<S: Surface + ?Sized>(
    sim: &Sim,
    onto: &mut S,
    sprites: &mut Sprites,
    wander: Point,
) -> Vec<Label> {
    let middle = layout::centre(sim.size);
    let mut labels = Vec::new();
    for body in Body::ALL {
        let shown = sim.shown(body);
        if shown <= 0.0 {
            continue;
        }
        let at = layout::body_at(body, sim.clock, sim.size);
        let here = || {
            sim.flyers
                .iter()
                .filter(move |flyer| flyer.body == body && flyer.arrived)
        };
        let scene = Scene {
            clock: sim.clock,
            busy: here().next().is_some(),
            failing: here().any(|flyer| matches!(flyer.status, Status::Failing | Status::Fixing)),
            away: (at.down - middle.down).atan2(at.across - middle.across),
        };
        let at = at.moved(wander.across, wander.down);
        if shown < 1.0 {
            body.draw(&mut Dithered::new(&mut *onto, shown), sprites, at, &scene);
        } else {
            body.draw(onto, sprites, at, &scene);
        }
        let width = f64::from(font::width(body.label())) + 2.0;
        labels.push(Label {
            left: at.across - width / 2.0,
            top: at.down + label_drop(body),
            width,
        });
    }
    labels
}

fn body_labels<S: Surface + ?Sized>(sim: &Sim, onto: &mut S, sprites: &mut Sprites, wander: Point) {
    for body in Body::ALL.into_iter().filter(|body| sim.shown(*body) > 0.6) {
        let at = layout::body_at(body, sim.clock, sim.size)
            .moved(wander.across, wander.down + label_drop(body) + 1.0);
        let busy = sim
            .flyers
            .iter()
            .any(|flyer| flyer.body == body && flyer.arrived);
        let colour = if busy { palette::WHITE } else { palette::MUTED };
        font::write_centred(onto, sprites, body.label(), at, colour);
    }
    for (body, there, hidden) in sim.crowds() {
        let at = layout::body_at(body, sim.clock, sim.size)
            .moved(wander.across, wander.down + label_drop(body) + 8.0);
        let count = format!("{there} PLUS {hidden}");
        font::write_centred(onto, sprites, &count, at, palette::MUTED);
    }
}

/// An arrived craft rides a gentle swell.
fn bobbed(sim: &Sim, flyer: &Flyer) -> Point {
    if !flyer.arrived || sim.motion == Motion::Reduced {
        return flyer.at;
    }
    let reach = if flyer.kind() == Kind::Mother {
        0.8
    } else {
        1.2
    };
    flyer
        .at
        .moved(0.0, (sim.clock * 1.3 + flyer.phase).sin() * reach)
}

fn draw_craft<S: Surface + ?Sized>(
    sim: &Sim,
    onto: &mut S,
    sprites: &mut Sprites,
    flyer: &Flyer,
    at: Point,
) {
    let mother = flyer.kind() == Kind::Mother;
    let drive = flyer.drive.max(if flyer.speed > 5.0 { 10.0 } else { 0.0 });
    let hull = if mother {
        let beat = pen::whole((sim.clock * (2.0 + drive * 0.03)).floor()).rem_euclid(4);
        Hull::Mother(match beat {
            1 => Stride::Fore,
            3 => Stride::Back,
            _ => Stride::Rest,
        })
    } else {
        Hull::Scout
    };
    let (sin, cos) = flyer.angle.sin_cos();
    let pods: Vec<_> = (0_u8..)
        .zip(&flyer.pods)
        .map(|(index, &race)| {
            let back = 14_u8.saturating_add(index.saturating_mul(8));
            let trailed = flyer
                .trail
                .get(
                    usize::from(back)
                        .saturating_sub(1)
                        .min(flyer.trail.len().saturating_sub(1)),
                )
                .filter(|_| !flyer.arrived && flyer.trail.len() >= 28);
            let behind = flyer
                .at
                .moved(-cos * f64::from(back), -sin * f64::from(back));
            let spot = trailed.copied().unwrap_or(behind);
            let moved = Point::new(at.across - flyer.at.across, at.down - flyer.at.down);
            (race, spot.moved(moved.across, moved.down))
        })
        .collect();
    let dark = matches!(flyer.status, Status::Iceboxed | Status::Blocked);
    let craft = Craft {
        race: flyer.race,
        hull,
        at,
        angle: flyer.angle.rem_euclid(TAU),
        load: (!dark).then_some(drive),
        light: light(flyer.status),
        phase: flyer.phase,
        pods: &pods,
    };
    craft::draw(onto, sprites, &craft, sim.clock);
}

/// How far under a body's middle its label starts.
fn label_drop(body: Body) -> f64 {
    match body {
        Body::Merge => 20.0,
        Body::Plan
        | Body::Implement
        | Body::CheckQueue
        | Body::Lint
        | Body::Typecheck
        | Body::Format
        | Body::Test
        | Body::Build
        | Body::Other
        | Body::Icebox
        | Body::Review
        | Body::PullRequest
        | Body::Ci
        | Body::AiReview
        | Body::HumanReview => f64::from(body.radius()) + 5.0,
    }
}

/// The craft's label under it, or above where that is taken, with a chevron for each extra layer of its stack.
fn tag<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    taken: &mut Vec<Label>,
    flyer: &Flyer,
    at: Point,
) {
    let width = f64::from(font::width(&flyer.label));
    let drop = if flyer.kind() == Kind::Mother {
        20.0
    } else {
        8.0
    };
    let below = Label {
        left: at.across - width / 2.0,
        top: at.down + drop,
        width,
    };
    let above = Label {
        top: at.down - drop - 5.0,
        ..below
    };
    let free = |label: Label| !taken.iter().any(|other| label.overlaps(*other));
    // above a craft that needs you is where its bubble goes
    let marked = matches!(flyer.status, Status::NeedsYou | Status::Failing);
    let label = if free(below) || marked || !free(above) {
        below
    } else {
        above
    };
    taken.push(label);
    let colour = match flyer.status {
        Status::NeedsYou => palette::AMBER,
        Status::Failing => palette::RED,
        Status::Merged => palette::GREEN,
        Status::Closed
        | Status::Iceboxed
        | Status::Blocked
        | Status::Conflict
        | Status::Fixing
        | Status::OutOfUsage
        | Status::Waiting
        | Status::Working
        | Status::Idle => palette::GREY,
    };
    let middle = Point::new(at.across, label.top);
    font::write_centred(onto, sprites, &flyer.label, middle, colour);
    for chevron in 0..flyer.chevrons {
        let down = f64::from(u32::try_from(chevron).unwrap_or(0)) * 3.0 - 1.0;
        let spot = middle.moved(width / 2.0 + 2.0, down);
        font::write(onto, sprites, "^", spot, palette::WHITE);
    }
}
