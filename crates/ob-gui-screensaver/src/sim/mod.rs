//! The fleet in motion. The caller brings the clock and the seed, so the same ones with the same fleets always give
//! the same frames.

mod berth;
mod exit;
mod flight;
mod idle;
mod layout;
mod paint;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{FRAC_PI_2, PI};
use std::time::Duration;

use crate::body::Body;
use crate::craft::Race;
use crate::fleet::{Fleet, Mother, Place, Ship, Status};
use crate::palette::{self, Colour};
use crate::pen::Point;
use crate::seed::Seed;
use crate::surface::{Sprites, Surface};

use berth::{Berth, Harbour};
use exit::{Exit, Way};
use flight::{Helm, Kind, Neighbour};
use idle::Doing;
use ob_proto::gui::{Departure, DepartureOutcome};
use ob_state::Stage;

/// How long a body takes to come or go.
const FADE: f64 = 0.5;
/// The longest a step moves, so a stalled window does not fling craft across the screen.
const LONGEST_STEP: f64 = 0.1;
const TRAIL: usize = 30;
const PARTICLES: usize = 160;
/// The most stars merged work adds to the sky.
const NEW_STARS: usize = 60;
/// How long the ring of a merge lasts.
const RIPPLE: f64 = 2.4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Full,
    /// One still frame for each fleet: craft sit in their seats and time stands.
    Reduced,
}

/// What tells craft apart.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Mother(String),
    Ship(String),
}

#[derive(Clone, Debug)]
struct Flyer {
    key: Key,
    label: String,
    race: Race,
    pods: Vec<Race>,
    chevrons: usize,
    body: Body,
    /// The seat at the body; an escort's place by its mother.
    slot: usize,
    /// The armada whose mother it flies with.
    escorts: Option<String>,
    status: Status,
    load: Option<f64>,
    at: Point,
    velocity: Point,
    /// Speed against the body it follows.
    speed: f64,
    angle: f64,
    /// The engine load shown, easing after `load`.
    drive: f64,
    arrived: bool,
    /// Sets its bobbing and flicker apart.
    phase: f64,
    /// Where it has been, newest first, for the pods it tows.
    trail: VecDeque<Point>,
    mergeable: bool,
    problems: u64,
    /// Set once it is leaving; it no longer takes a seat or holds a body.
    exit: Option<Exit>,
}

impl Flyer {
    const fn kind(&self) -> Kind {
        match (&self.key, &self.escorts) {
            (Key::Mother(_), _) => Kind::Mother,
            (Key::Ship(_), Some(_)) => Kind::Escort,
            (Key::Ship(_), None) => Kind::Ship,
        }
    }

    /// Past the last seat, so the body's counter stands for it.
    fn hidden(&self) -> bool {
        self.exit.is_none() && self.kind() == Kind::Ship && self.slot >= layout::SEATS
    }

    /// Holding a seat at its body.
    const fn seated(&self) -> bool {
        self.exit.is_none() && matches!(self.kind(), Kind::Ship)
    }

    const fn doing(&self) -> Doing {
        Doing {
            status: self.status,
            body: self.body,
            kind: self.kind(),
            mergeable: self.mergeable,
            problems: self.problems,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    at: Point,
    velocity: Point,
    /// Seconds left.
    life: f64,
    colour: Colour,
}

/// Whether there is a fleet to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Loading,
    Live,
    /// The server stopped answering: everything holds still.
    Lost,
}

/// Where a craft stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot<'sim> {
    pub ws: &'sim str,
    pub at: Point,
    pub arrived: bool,
}

/// What a new fleet changes about the craft of the last one.
#[derive(Debug)]
struct Change {
    /// Craft of the last fleet not yet found in the new one.
    old: BTreeMap<Key, Flyer>,
    leaving: Vec<Flyer>,
    new: BTreeSet<Key>,
    /// An armada's craft fall one after another, and their mother last.
    falls: u32,
}

impl From<Vec<Flyer>> for Change {
    fn from(flyers: Vec<Flyer>) -> Self {
        let (leaving, staying): (Vec<Flyer>, Vec<Flyer>) =
            flyers.into_iter().partition(|flyer| flyer.exit.is_some());
        Self {
            old: staying
                .into_iter()
                .map(|flyer| (flyer.key.clone(), flyer))
                .collect(),
            leaving,
            new: BTreeSet::new(),
            falls: 0,
        }
    }
}

impl Change {
    /// The craft the last fleet had for `key`, which is still about.
    fn keep(&mut self, key: &Key) -> Option<Flyer> {
        self.leaving.retain(|flyer| flyer.key != *key);
        let was = self.old.remove(key);
        if was.is_none() {
            self.new.insert(key.clone());
        }
        was
    }

    /// See off the craft of merged or closed work.
    fn retire(&mut self, key: &Key, way: Way) {
        // a counted craft was never drawn, so it has no way out to show
        if let Some(was) = self.old.remove(key).filter(|was| !was.hidden()) {
            self.leaving.push(leave(was, way, self.falls));
            self.falls = self.falls.saturating_add(u32::from(way == Way::Fall));
        }
    }

    /// Every craft on its way out, the ones the new fleet no longer has among them.
    fn leaving(self, departures: &[Departure]) -> impl Iterator<Item = Flyer> + '_ {
        let vanished = self
            .old
            .into_values()
            .filter(|flyer| !flyer.hidden())
            .map(|flyer| {
                let way = way_of(&flyer.key, departures);
                leave(flyer, way, 0)
            });
        self.leaving.into_iter().chain(vanished)
    }
}

/// A craft on its way out, the `turn`th of those falling in together.
fn leave(flyer: Flyer, way: Way, turn: u32) -> Flyer {
    let delay = Duration::from_secs_f64(f64::from(turn) * exit::STAGGER);
    Flyer {
        exit: Some(Exit::new(way, flyer.at, flyer.angle, delay)),
        escorts: None,
        trail: VecDeque::new(),
        ..flyer
    }
}

/// Why a craft that is no longer in the fleet left.
fn way_of(key: &Key, departures: &[Departure]) -> Way {
    let outcome = departures.iter().find_map(|departure| match key {
        Key::Ship(ws) if *ws == departure.ws => Some(departure.outcome),
        Key::Ship(_) | Key::Mother(_) => None,
    });
    match outcome {
        Some(DepartureOutcome::Merged) => Way::Fall,
        Some(DepartureOutcome::Closed) => Way::CastOff,
        _ => Way::Fade,
    }
}

/// Exhaust behind a hard working craft, and smoke from a failing one.
fn sparks(
    seed: &mut Seed,
    flyer: &Flyer,
    (drive, angle): (f64, f64),
    dt: f64,
) -> [Option<Particle>; 2] {
    let exhaust = (drive > 60.0 && !flyer.hidden() && seed.next() < dt * 7.0).then(|| {
        let (sin, cos) = angle.sin_cos();
        Particle {
            at: flyer.at.moved(-cos * 17.0, -sin * 17.0),
            velocity: Point::new(
                -cos * 9.0 + seed.between(-3.0, 3.0),
                -sin * 9.0 + seed.between(-3.0, 3.0),
            ),
            life: 1.0,
            colour: palette::SKY_BLUE,
        }
    });
    let smoke = (flyer.status == Status::Failing && !flyer.hidden() && seed.next() < dt * 5.0)
        .then(|| {
            let ember = seed.next() < 0.3;
            Particle {
                at: flyer.at.moved(seed.between(-3.0, 3.0), 0.0),
                velocity: Point::new(seed.between(-2.0, 2.0), -6.0),
                life: 1.6,
                colour: if ember { palette::RED } else { palette::FAINT },
            }
        });
    [exhaust, smoke]
}

/// The screensaver's scene: feed it fleets with [`Sim::sync`], move it with [`Sim::step`] and draw it with
/// [`Sim::paint`].
#[derive(Debug)]
pub struct Sim {
    size: (u32, u32),
    motion: Motion,
    /// Whether craft and mother ships carry their names.
    labels: bool,
    seed: Seed,
    clock: f64,
    link: Link,
    /// Seconds since the link was lost, for what still blinks.
    lost_for: f64,
    /// When each merge's ring started.
    ripples: Vec<f64>,
    /// A star for each merge, and when it was lit.
    stars: VecDeque<(Point, f64)>,
    /// When the usage limit resets, as the caller words it.
    reset: Option<String>,
    /// Mothers first, so their escorts see where they are now.
    flyers: Vec<Flyer>,
    /// How much of each body shows.
    shown: BTreeMap<usize, f64>,
    /// Where each armada's mother waits, by the armada's name.
    berths: BTreeMap<String, (Body, Berth)>,
    particles: Vec<Particle>,
}

fn index_of(body: Body) -> usize {
    Body::ALL
        .iter()
        .position(|each| *each == body)
        .unwrap_or_default()
}

impl Sim {
    /// A scene of `size` art pixels; the design is 640 by 360.
    #[must_use]
    pub fn new(seed: u64, size: (u32, u32), motion: Motion) -> Self {
        Self {
            size,
            motion,
            labels: true,
            seed: Seed::new(seed),
            clock: 0.0,
            link: Link::Loading,
            lost_for: 0.0,
            ripples: Vec::new(),
            stars: VecDeque::new(),
            reset: None,
            flyers: Vec::new(),
            shown: BTreeMap::new(),
            berths: BTreeMap::new(),
            particles: Vec::new(),
        }
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        if self.motion == Motion::Reduced {
            self.settle();
        }
    }

    /// The server stopped answering: hold everything where it is until the next [`Sim::sync`].
    pub fn lose(&mut self) {
        if self.link == Link::Live {
            self.link = Link::Lost;
            self.lost_for = 0.0;
        }
    }

    /// When the usage limit resets, shown while a craft is out of usage.
    pub fn set_reset(&mut self, reset: Option<String>) {
        self.reset = reset;
    }

    /// Name craft and mother ships, or leave them bare, from the next fleet on.
    #[must_use]
    pub const fn with_labels(mut self, labels: bool) -> Self {
        self.labels = labels;
        self
    }

    /// Take in a new fleet. Craft in the first one start in their seats; later ones fly in, and those that are gone
    /// leave by why they left. What merged or closed before the first one is not replayed.
    pub fn sync(&mut self, fleet: &Fleet) {
        let first = self.link == Link::Loading;
        let mut change = Change::from(std::mem::take(&mut self.flyers));
        let ships = self.sync_ships(fleet, &mut change);
        self.sync_mothers(fleet, &mut change);
        self.flyers.extend(ships);
        self.seat_all();
        if first || self.motion == Motion::Reduced {
            self.settle();
        } else {
            let entry = Point::new(-24.0, f64::from(self.size.1) * 0.3);
            self.flyers
                .iter_mut()
                .filter(|flyer| change.new.contains(&flyer.key))
                .for_each(|flyer| flyer.at = entry);
            self.flyers.extend(change.leaving(&fleet.departures));
        }
        self.link = Link::Live;
    }

    /// The craft of the fleet's ships that are still about.
    fn sync_ships(&mut self, fleet: &Fleet, change: &mut Change) -> Vec<Flyer> {
        let mut ships = Vec::new();
        for ship in &fleet.ships {
            let key = Key::Ship(ship.ws.clone());
            let way = match (ship.status, ship.place) {
                (Status::Merged, _) => Some(Way::Fall),
                (_, Place::CastOff) => Some(Way::CastOff),
                _ => None,
            };
            if let Some(way) = way {
                change.retire(&key, way);
                continue;
            }
            let was = change.keep(&key);
            ships.extend(self.ship(key, ship, &fleet.mothers, was));
        }
        ships
    }

    fn sync_mothers(&mut self, fleet: &Fleet, change: &mut Change) {
        for mother in &fleet.mothers {
            let key = Key::Mother(mother.armada.clone());
            if mother.finished {
                change.retire(&key, Way::Fall);
                continue;
            }
            let was = change.keep(&key);
            let flyer = self.mother(key, mother, was);
            self.flyers.push(flyer);
        }
    }

    fn flyer(&mut self, key: Key, race: Race, body: Body, was: Option<Flyer>) -> Flyer {
        match was {
            Some(was) if was.body == body => Flyer { race, ..was },
            Some(was) => Flyer {
                race,
                body,
                slot: usize::MAX,
                arrived: false,
                ..was
            },
            None => Flyer {
                key,
                label: String::new(),
                race,
                pods: Vec::new(),
                chevrons: 0,
                body,
                slot: usize::MAX,
                escorts: None,
                status: Status::Idle,
                load: None,
                at: Point::default(),
                velocity: Point::default(),
                speed: 0.0,
                angle: 0.0,
                drive: 0.0,
                arrived: false,
                phase: self.seed.next() * 9.0,
                trail: VecDeque::new(),
                mergeable: false,
                problems: 0,
                exit: None,
            },
        }
    }

    fn mother(&mut self, key: Key, mother: &Mother, was: Option<Flyer>) -> Flyer {
        Flyer {
            label: self.label(&mother.armada).chars().take(12).collect(),
            status: Status::Working,
            ..self.flyer(key, mother.race, mother.body, was)
        }
    }

    const fn label<'name>(&self, name: &'name str) -> &'name str {
        if self.labels { name } else { "" }
    }

    /// `None` for a ship that has no place to be.
    fn ship(
        &mut self,
        key: Key,
        ship: &Ship,
        mothers: &[Mother],
        was: Option<Flyer>,
    ) -> Option<Flyer> {
        let escort = mothers.iter().find_map(|mother| {
            let index = mother.escorts.iter().position(|ws| *ws == ship.ws)?;
            Some((mother.armada.clone(), index, mother.body))
        });
        let body = match (&escort, ship.place, &was) {
            // an escort is wherever its mother is
            (Some((.., body)), ..) => *body,
            // it stays where it is
            (None, Place::Hold(_), Some(was)) => was.body,
            (None, place, _) => place.body()?,
        };
        let flyer = self.flyer(key, ship.race, body, was);
        // leaving a mother frees the slot it had beside her
        let slot = match (&escort, &flyer.escorts) {
            (Some((_, index, _)), _) => *index,
            (None, Some(_)) => usize::MAX,
            (None, None) => flyer.slot,
        };
        Some(Flyer {
            label: self.label(&ship.label).to_owned(),
            pods: ship.pods.clone(),
            chevrons: ship.chevrons,
            status: ship.status,
            load: ship.load,
            mergeable: ship.stage == Stage::Mergeable,
            problems: ship.problems,
            escorts: escort.map(|(armada, ..)| armada),
            slot,
            ..flyer
        })
    }

    /// Give every craft without a seat the lowest free one at its body, so a freed seat takes a hidden craft.
    fn seat_all(&mut self) {
        let mut taken: BTreeSet<(usize, usize)> = self
            .flyers
            .iter()
            .filter(|flyer| flyer.seated() && !flyer.hidden())
            .map(|flyer| (index_of(flyer.body), flyer.slot))
            .collect();
        for flyer in &mut self.flyers {
            if !flyer.seated() || !flyer.hidden() {
                continue;
            }
            let body = index_of(flyer.body);
            let free = (0..=taken.len()).find(|slot| !taken.contains(&(body, *slot)));
            flyer.slot = free.unwrap_or(usize::MAX);
            taken.insert((body, flyer.slot));
        }
    }

    /// Give every mother a berth clear of the planets and the other armadas, keeping the one she has at that planet while it is.
    fn moor(&mut self) {
        let wanted = self.wanted();
        let bodies = Body::ALL
            .into_iter()
            .filter(|body| wanted.contains(&index_of(*body)));
        let mut harbour = Harbour::new(bodies, self.clock, self.size);
        let mothers: Vec<(&String, Body)> = self
            .flyers
            .iter()
            .filter(|flyer| flyer.exit.is_none())
            .filter_map(|flyer| match &flyer.key {
                Key::Mother(name) => Some((name, flyer.body)),
                Key::Ship(_) => None,
            })
            .collect();
        // those that stay put go first, so a newcomer never moves them
        let mut berths: BTreeMap<String, (Body, Berth)> = mothers
            .iter()
            .filter_map(|&(name, body)| {
                let (_, berth) = *self.berths.get(name).filter(|(at, _)| *at == body)?;
                Some((name.clone(), (body, harbour.keep(body, berth)?)))
            })
            .collect();
        for (name, body) in mothers {
            berths
                .entry(name.clone())
                .or_insert_with(|| (body, harbour.take(body)));
        }
        self.berths = berths;
    }

    /// Put every craft in its seat at once, with every body fully there or gone.
    fn settle(&mut self) {
        self.moor();
        for index in 0..self.flyers.len() {
            let Some(flyer) = self.flyers.get(index) else {
                continue;
            };
            let (at, round) = self.goal(flyer);
            let angle = Self::resting(flyer, round);
            if let Some(flyer) = self.flyers.get_mut(index) {
                flyer.at = at;
                flyer.angle = angle;
                flyer.velocity = Point::default();
                flyer.speed = 0.0;
                flyer.drive = flyer.load.unwrap_or(0.0);
                flyer.arrived = true;
                flyer.trail.clear();
            }
        }
        // a mother's engines follow her escorts, which have theirs by now
        let drives: Vec<f64> = self
            .flyers
            .iter()
            .map(|flyer| self.load_of(flyer))
            .collect();
        for (flyer, drive) in self.flyers.iter_mut().zip(drives) {
            flyer.drive = drive;
        }
        let wanted = self.wanted();
        self.shown = wanted.into_iter().map(|body| (body, 1.0)).collect();
    }

    /// A mother's load is her busiest escort's.
    fn load_of(&self, flyer: &Flyer) -> f64 {
        match &flyer.key {
            Key::Mother(name) => self
                .flyers
                .iter()
                .filter(|other| other.escorts.as_ref() == Some(name))
                .map(|other| other.drive)
                .fold(0.0, f64::max),
            Key::Ship(_) => flyer.load.unwrap_or(0.0),
        }
    }

    fn mother_of(&self, flyer: &Flyer) -> Option<&Flyer> {
        self.flyers.iter().find(|other| {
            matches!((&other.key, &flyer.escorts), (Key::Mother(name), Some(of)) if name == of)
        })
    }

    /// Where a craft is heading, and the angle round what it circles there.
    fn goal(&self, flyer: &Flyer) -> (Point, f64) {
        match flyer.kind() {
            Kind::Mother => {
                let berth = match &flyer.key {
                    Key::Mother(name) => self
                        .berths
                        .get(name)
                        .map_or_else(Berth::default, |&(_, berth)| berth),
                    Key::Ship(_) => Berth::default(),
                };
                (berth::at(flyer.body, berth, self.clock, self.size), 0.0)
            }
            Kind::Escort => self.escort_goal(flyer),
            Kind::Ship => {
                let rank = self
                    .ranked(flyer.body)
                    .filter(|other| other.slot < flyer.slot)
                    .count();
                layout::seat(
                    flyer.body,
                    flyer.slot,
                    (rank, self.ranked(flyer.body).count()),
                    self.clock,
                    self.size,
                )
            }
        }
    }

    /// The craft on a body's first orbit, which share it out evenly.
    fn ranked(&self, body: Body) -> impl Iterator<Item = &Flyer> {
        self.flyers
            .iter()
            .filter(move |other| other.seated() && other.body == body && other.slot < layout::INNER)
    }

    /// Circling an arrived mother, or in formation behind one under way.
    fn escort_goal(&self, flyer: &Flyer) -> (Point, f64) {
        const FORMATION: [(f64, f64); 6] = [
            (-4.0, -19.0),
            (-4.0, 19.0),
            (-28.0, -12.0),
            (-28.0, 12.0),
            (20.0, -17.0),
            (20.0, 17.0),
        ];
        let mother = self.flyers.iter().find(|other| {
            matches!((&other.key, &flyer.escorts), (Key::Mother(name), Some(of)) if name == of)
        });
        let Some(mother) = mother else {
            return (layout::body_at(flyer.body, self.clock, self.size), 0.0);
        };
        let number = |value: usize| f64::from(u32::try_from(value).unwrap_or(u32::MAX));
        if mother.arrived {
            let escorts = self
                .flyers
                .iter()
                .filter(|other| other.escorts == flyer.escorts)
                .count();
            let angle = number(flyer.slot) / number(escorts.max(1)) * 2.0 * PI + self.clock * 0.16;
            let (sin, cos) = angle.sin_cos();
            return (mother.at.moved(cos * 31.0, sin * 19.0), angle);
        }
        let place = flyer.slot.checked_rem(FORMATION.len()).unwrap_or(0);
        let (along, out) = FORMATION.get(place).copied().unwrap_or_default();
        let (sin, cos) = mother.angle.sin_cos();
        (
            mother
                .at
                .moved(along * cos - out * sin, along * sin + out * cos),
            mother.angle - FRAC_PI_2,
        )
    }

    /// The heading of a craft that is not going anywhere.
    fn resting(flyer: &Flyer, round: f64) -> f64 {
        let checking = matches!(
            flyer.body,
            Body::Lint | Body::Typecheck | Body::Format | Body::Test | Body::Build | Body::Other
        );
        match flyer.kind() {
            // stern to the buoy it is moored to
            Kind::Ship | Kind::Escort if flyer.status == Status::Blocked => 0.0,
            Kind::Mother => 0.0,
            // nose to the body it works on
            Kind::Ship if checking && flyer.status == Status::Working => round + PI,
            Kind::Ship | Kind::Escort => round + FRAC_PI_2,
        }
    }

    /// The bodies with a craft there or on its way, and the black hole, which always shows.
    fn wanted(&self) -> BTreeSet<usize> {
        self.flyers
            .iter()
            .filter(|flyer| flyer.exit.is_none())
            .map(|flyer| flyer.body)
            .chain([Body::Merge])
            .map(index_of)
            .collect()
    }

    /// Move the scene on. Does nothing under reduced motion.
    pub fn step(&mut self, elapsed: Duration) {
        if self.motion == Motion::Reduced {
            return;
        }
        let dt = elapsed.as_secs_f64().min(LONGEST_STEP);
        if self.link == Link::Lost {
            self.lost_for += dt;
            return;
        }
        self.clock += dt;
        self.fade(dt);
        self.moor();
        for index in 0..self.flyers.len() {
            if self
                .flyers
                .get(index)
                .is_some_and(|flyer| flyer.exit.is_some())
            {
                self.depart(index, dt);
            } else {
                self.fly(index, dt);
            }
        }
        self.flyers
            .retain(|flyer| flyer.exit.is_none_or(|exit| exit.part() < 1.0));
        let clock = self.clock;
        self.ripples.retain(|start| clock - start < RIPPLE);
        self.particles.retain_mut(|particle| {
            particle.at = particle
                .at
                .moved(particle.velocity.across * dt, particle.velocity.down * dt);
            particle.life -= dt;
            particle.life > 0.0
        });
        let spare = self.particles.len().saturating_sub(PARTICLES);
        self.particles.drain(..spare);
    }

    fn fade(&mut self, dt: f64) {
        let wanted = self.wanted();
        for body in &wanted {
            self.shown.entry(*body).or_insert(0.0);
        }
        self.shown.retain(|body, shown| {
            let change = dt / FADE;
            *shown = if wanted.contains(body) {
                (*shown + change).min(1.0)
            } else {
                (*shown - change).max(0.0)
            };
            *shown > 0.0
        });
    }

    /// Move a leaving craft, and light a star for one that fell in.
    fn depart(&mut self, index: usize, dt: f64) {
        let hole = layout::body_at(Body::Merge, self.clock, self.size);
        let width = f64::from(self.size.0);
        let Some(flyer) = self.flyers.get_mut(index) else {
            return;
        };
        let Some(exit) = flyer.exit.map(|exit| exit.older(dt)) else {
            return;
        };
        let pose = exit.pose(hole, width);
        flyer.exit = Some(exit);
        flyer.at = pose.at;
        flyer.angle = pose.angle;
        flyer.arrived = false;
        flyer.speed = 0.0;
        flyer.drive = if exit.way == Way::Fall {
            90.0
        } else {
            flyer.drive
        };
        if exit.way == Way::Fall && exit.part() >= 1.0 {
            self.ripples.push(self.clock);
            let spot = Point::new(
                self.seed.next() * width,
                self.seed.next() * f64::from(self.size.1),
            );
            self.stars.push_back((spot, self.clock));
            let spare = self.stars.len().saturating_sub(NEW_STARS);
            self.stars.drain(..spare);
        }
    }

    fn fly(&mut self, index: usize, dt: f64) {
        let Some(flyer) = self.flyers.get(index) else {
            return;
        };
        let (goal, round) = self.goal(flyer);
        let kind = flyer.kind();
        // an escort is not there before its mother is
        let waiting =
            kind == Kind::Escort && self.mother_of(flyer).is_some_and(|mother| !mother.arrived);
        let near = match kind {
            Kind::Ship => 5.0,
            Kind::Mother => 9.0,
            // its mark circles the mother, and it trails that by this much
            Kind::Escort => 20.0,
        };
        let arrived = flyer.arrived || !waiting && flight::distance(goal, flyer.at) < near;
        let load = self.load_of(flyer);
        let drive = flyer.drive + (load - flyer.drive) * (dt * 1.2).min(1.0);
        let drift = self.mother_of(flyer).map_or_else(
            || layout::drift(flyer.body, self.clock, self.size),
            |mother| mother.velocity,
        );
        let helm = Helm {
            at: flyer.at,
            velocity: flyer.velocity,
            goal,
            drift,
            load: drive,
            kind,
            arrived,
        };
        let neighbours = self
            .flyers
            .iter()
            .enumerate()
            .filter(|(other, craft)| {
                *other != index
                    && craft.exit.is_none()
                    && !craft.hidden()
                    && !(arrived && craft.arrived)
            })
            .map(|(_, craft)| Neighbour {
                at: craft.at,
                mother: craft.kind() == Kind::Mother,
            });
        let bodies = Body::ALL
            .into_iter()
            .filter(|body| self.shown.contains_key(&index_of(*body)))
            .map(|body| (body, layout::body_at(body, self.clock, self.size)));
        let velocity = flight::steer(&helm, neighbours, bodies, dt);
        let speed = (velocity.across - drift.across).hypot(velocity.down - drift.down);
        let heading = match () {
            // it tumbles until the repair starts
            () if flyer.status == Status::Failing && arrived => flyer.angle + 0.5,
            () if speed > 5.0 => velocity.down.atan2(velocity.across),
            () => Self::resting(flyer, round),
        };
        let share = dt * if kind == Kind::Mother { 0.8 } else { 1.7 };
        let angle = flight::turn(flyer.angle, heading, share);
        let sparks = sparks(&mut self.seed, flyer, (drive, angle), dt);
        self.particles.extend(sparks.into_iter().flatten());
        let Some(flyer) = self.flyers.get_mut(index) else {
            return;
        };
        flyer.velocity = velocity;
        flyer.at = flyer.at.moved(velocity.across * dt, velocity.down * dt);
        flyer.speed = speed;
        flyer.angle = angle;
        flyer.drive = drive;
        flyer.arrived = arrived;
        let moved = flyer
            .trail
            .front()
            .is_none_or(|last| flight::distance(*last, flyer.at) > 1.0);
        if !flyer.pods.is_empty() && moved {
            flyer.trail.push_front(flyer.at);
            flyer.trail.truncate(TRAIL);
        }
    }

    /// Draw the frame.
    pub fn paint<S: Surface + ?Sized>(&self, onto: &mut S, sprites: &mut Sprites) {
        paint::frame(self, onto, sprites);
    }

    /// How much of a body shows, from 0 to 1.
    #[must_use]
    pub fn shown(&self, body: Body) -> f64 {
        self.shown.get(&index_of(body)).copied().unwrap_or(0.0)
    }

    /// Every drawn ship.
    pub fn ships(&self) -> impl Iterator<Item = Spot<'_>> {
        self.flyers
            .iter()
            .filter(|flyer| !flyer.hidden())
            .filter_map(|flyer| match &flyer.key {
                Key::Ship(ws) => Some(Spot {
                    ws,
                    at: flyer.at,
                    arrived: flyer.arrived,
                }),
                Key::Mother(_) => None,
            })
    }

    /// The bodies with more craft than seats: how many are there, and how many of them the counter stands for.
    pub fn crowds(&self) -> impl Iterator<Item = (Body, usize, usize)> + '_ {
        Body::ALL.into_iter().filter_map(|body| {
            let here = || {
                self.flyers
                    .iter()
                    .filter(move |flyer| flyer.seated() && flyer.body == body)
            };
            let hidden = here().filter(|flyer| flyer.hidden()).count();
            (hidden > 0).then(|| (body, here().count(), hidden))
        })
    }
}
