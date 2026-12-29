//! The fleet in motion. The caller brings the clock and the seed, so the same ones with the same fleets always give
//! the same frames.

mod flight;
mod layout;
mod paint;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{FRAC_PI_2, PI};
use std::time::Duration;

use crate::body::Body;
use crate::craft::Race;
use crate::fleet::{Fleet, Mother, Ship, Status};
use crate::pen::Point;
use crate::seed::Seed;
use crate::surface::{Sprites, Surface};

use flight::{Helm, Kind, Neighbour};

/// How long a body takes to come or go.
const FADE: f64 = 0.5;
/// The longest a step moves, so a stalled window does not fling craft across the screen.
const LONGEST_STEP: f64 = 0.1;
const TRAIL: usize = 30;
const PARTICLES: usize = 160;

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
        self.kind() == Kind::Ship && self.slot >= layout::SEATS
    }
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    at: Point,
    velocity: Point,
    /// Seconds left.
    life: f64,
}

/// Where a craft stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot<'sim> {
    pub ws: &'sim str,
    pub at: Point,
    pub arrived: bool,
}

/// The screensaver's scene: feed it fleets with [`Sim::sync`], move it with [`Sim::step`] and draw it with
/// [`Sim::paint`].
#[derive(Debug)]
pub struct Sim {
    size: (u32, u32),
    motion: Motion,
    seed: Seed,
    clock: f64,
    synced: bool,
    /// Mothers first, so their escorts see where they are now.
    flyers: Vec<Flyer>,
    /// How much of each body shows.
    shown: BTreeMap<usize, f64>,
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
            seed: Seed::new(seed),
            clock: 0.0,
            synced: false,
            flyers: Vec::new(),
            shown: BTreeMap::new(),
            particles: Vec::new(),
        }
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        if self.motion == Motion::Reduced {
            self.settle();
        }
    }

    /// Take in a new fleet. Craft in the first one start in their seats; later ones fly in.
    pub fn sync(&mut self, fleet: &Fleet) {
        let mut old: BTreeMap<Key, Flyer> = std::mem::take(&mut self.flyers)
            .into_iter()
            .map(|flyer| (flyer.key.clone(), flyer))
            .collect();
        let mut new = BTreeSet::new();
        for mother in &fleet.mothers {
            let key = Key::Mother(mother.armada.clone());
            let was = old.remove(&key);
            if was.is_none() {
                new.insert(key.clone());
            }
            let flyer = self.mother(key, mother, was);
            self.flyers.push(flyer);
        }
        for ship in &fleet.ships {
            let key = Key::Ship(ship.ws.clone());
            let was = old.remove(&key);
            if was.is_none() {
                new.insert(key.clone());
            }
            if let Some(flyer) = self.ship(key, ship, &fleet.mothers, was) {
                self.flyers.push(flyer);
            }
        }
        self.seat_all();
        if !self.synced || self.motion == Motion::Reduced {
            self.settle();
        } else {
            let entry = Point::new(-24.0, f64::from(self.size.1) * 0.3);
            self.flyers
                .iter_mut()
                .filter(|flyer| new.contains(&flyer.key))
                .for_each(|flyer| flyer.at = entry);
        }
        self.synced = true;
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
            },
        }
    }

    fn mother(&mut self, key: Key, mother: &Mother, was: Option<Flyer>) -> Flyer {
        Flyer {
            label: mother.armada.chars().take(12).collect(),
            status: Status::Working,
            ..self.flyer(key, mother.race, mother.body, was)
        }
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
            (None, crate::fleet::Place::Hold(_), Some(was)) => was.body,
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
            label: ship.label.clone(),
            pods: ship.pods.clone(),
            chevrons: ship.chevrons,
            status: ship.status,
            load: ship.load,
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
            .filter(|flyer| flyer.kind() == Kind::Ship && !flyer.hidden())
            .map(|flyer| (index_of(flyer.body), flyer.slot))
            .collect();
        for flyer in &mut self.flyers {
            if flyer.kind() != Kind::Ship || !flyer.hidden() {
                continue;
            }
            let body = index_of(flyer.body);
            let free = (0..=taken.len()).find(|slot| !taken.contains(&(body, *slot)));
            flyer.slot = free.unwrap_or(usize::MAX);
            taken.insert((body, flyer.slot));
        }
    }

    /// Put every craft in its seat at once, with every body fully there or gone.
    fn settle(&mut self) {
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
            Kind::Mother => (layout::flagship_at(flyer.body, self.clock, self.size), 0.0),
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
        self.flyers.iter().filter(move |other| {
            other.kind() == Kind::Ship && other.body == body && other.slot < layout::INNER
        })
    }

    /// Circling an arrived mother, or in formation behind one under way.
    fn escort_goal(&self, flyer: &Flyer) -> (Point, f64) {
        const FORMATION: [(f64, f64); 6] = [
            (-6.0, -27.0),
            (-6.0, 27.0),
            (-39.0, -17.0),
            (-39.0, 17.0),
            (28.0, -23.0),
            (28.0, 23.0),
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
            return (mother.at.moved(cos * 47.0, sin * 27.0), angle);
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
        self.clock += dt;
        self.fade(dt);
        for index in 0..self.flyers.len() {
            self.fly(index, dt);
        }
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

    fn fly(&mut self, index: usize, dt: f64) {
        let Some(flyer) = self.flyers.get(index) else {
            return;
        };
        let (goal, round) = self.goal(flyer);
        let kind = flyer.kind();
        // an escort is not there before its mother is
        let waiting =
            kind == Kind::Escort && self.mother_of(flyer).is_some_and(|mother| !mother.arrived);
        let arrived = flyer.arrived
            || !waiting
                && flight::distance(goal, flyer.at) < if kind == Kind::Ship { 5.0 } else { 9.0 };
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
                *other != index && !craft.hidden() && !(arrived && craft.arrived)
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
        let heading = if speed > 5.0 {
            velocity.down.atan2(velocity.across)
        } else {
            Self::resting(flyer, round)
        };
        let share = dt * if kind == Kind::Mother { 0.8 } else { 1.7 };
        let angle = flight::turn(flyer.angle, heading, share);
        let exhaust = (drive > 60.0 && !flyer.hidden() && self.seed.next() < dt * 7.0).then(|| {
            let (sin, cos) = angle.sin_cos();
            Particle {
                at: flyer.at.moved(-cos * 17.0, -sin * 17.0),
                velocity: Point::new(
                    -cos * 9.0 + self.seed.between(-3.0, 3.0),
                    -sin * 9.0 + self.seed.between(-3.0, 3.0),
                ),
                life: 1.0,
            }
        });
        self.particles.extend(exhaust);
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
                    .filter(move |flyer| flyer.kind() == Kind::Ship && flyer.body == body)
            };
            let hidden = here().filter(|flyer| flyer.hidden()).count();
            (hidden > 0).then(|| (body, here().count(), hidden))
        })
    }
}
