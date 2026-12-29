//! Where an armada waits: beside its planet, on the side that faces the black hole, clear of every planet and armada.

use std::f64::consts::PI;

use crate::body::Body;
use crate::pen::Point;

use super::layout;

/// Half the room an armada takes: its mother, the escorts round it and its name.
const HALF: (f64, f64) = (39.0, 27.0);

/// Turns off the line to the black hole, the preferred first. Those under a quarter turn are on the merge side.
const TURNS: [f64; 14] = [
    0.0, 0.45, -0.45, 0.9, -0.9, 1.35, -1.35, 1.8, -1.8, 2.25, -2.25, 2.7, -2.7, PI,
];
const NEAR: u8 = 7;
/// How many steps out from the planet an armada may wait, and how long each is.
const REACHES: u8 = 16;
const STEP: f64 = 14.0;
/// Sky left between a planet and an armada, for a star's rays.
const GAP: f64 = 4.0;

/// A place round a planet, which holds while the planet moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Berth {
    turn: u8,
    reach: u8,
}

pub(super) fn at(body: Body, berth: Berth, clock: f64, size: (u32, u32)) -> Point {
    let (planet, middle) = (layout::body_at(body, clock, size), layout::centre(size));
    // the black hole is its own merge side: wait to its right
    let toward = if body == Body::Merge {
        0.0
    } else {
        (middle.down - planet.down).atan2(middle.across - planet.across)
    };
    let angle = toward + TURNS.get(usize::from(berth.turn)).copied().unwrap_or(0.0);
    let (sin, cos) = angle.sin_cos();
    let out = f64::from(body.radius()) + GAP + f64::from(berth.reach) * STEP;
    planet.moved(cos * (out + HALF.0), sin * (out + HALF.1))
}

/// The merge side from near to far, and only then the other side.
fn every() -> impl Iterator<Item = Berth> {
    [0..NEAR, NEAR..14].into_iter().flat_map(|turns| {
        (0..REACHES).flat_map(move |reach| turns.clone().map(move |turn| Berth { turn, reach }))
    })
}

fn overlaps(one: Point, other: Point, (across, down): (f64, f64)) -> bool {
    (one.across - other.across).abs() < across && (one.down - other.down).abs() < down
}

/// The scene a berth has to fit: the planets that show, and the armadas placed so far.
#[derive(Debug)]
pub(super) struct Harbour {
    planets: Vec<(Point, f64)>,
    taken: Vec<Point>,
    clock: f64,
    size: (u32, u32),
}

impl Harbour {
    pub(super) fn new(bodies: impl Iterator<Item = Body>, clock: f64, size: (u32, u32)) -> Self {
        let planets = bodies
            .map(|body| {
                let at = layout::body_at(body, clock, size);
                (at, f64::from(body.radius()) + GAP)
            })
            .collect();
        Self {
            planets,
            taken: Vec::new(),
            clock,
            size,
        }
    }

    fn free(&self, at: Point) -> bool {
        let (width, height) = (f64::from(self.size.0), f64::from(self.size.1));
        let inside = at.across >= HALF.0
            && at.across <= width - HALF.0
            && at.down >= HALF.1
            && at.down <= height - HALF.1;
        inside
            && !self.planets.iter().any(|&(planet, radius)| {
                // a hair under, so a berth that touches its planet is free
                overlaps(at, planet, (HALF.0 + radius - 0.5, HALF.1 + radius - 0.5))
            })
            && !self
                .taken
                .iter()
                .any(|&other| overlaps(at, other, (HALF.0 * 2.0, HALF.1 * 2.0)))
    }

    /// Take `held` if it is still clear.
    pub(super) fn keep(&mut self, body: Body, held: Berth) -> Option<Berth> {
        let spot = at(body, held, self.clock, self.size);
        self.free(spot).then(|| {
            self.taken.push(spot);
            held
        })
    }

    /// The best clear berth; the first of all on a screen with no room left.
    pub(super) fn take(&mut self, body: Body) -> Berth {
        every()
            .find_map(|berth| self.keep(body, berth))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::{HALF, Harbour, at, overlaps};
    use crate::body::Body;
    use crate::sim::layout;

    const SIZE: (u32, u32) = (640, 360);

    #[rstest]
    fn five_armadas_at_one_planet_stay_apart_and_off_it(#[values(0.0, 100.0, 1000.0)] clock: f64) {
        for body in Body::ALL {
            let mut harbour = Harbour::new([body, Body::Merge].into_iter(), clock, SIZE);
            let spots: Vec<_> = (0..5)
                .map(|_| {
                    let berth = harbour.take(body);
                    at(body, berth, clock, SIZE)
                })
                .collect();
            let planet = layout::body_at(body, clock, SIZE);
            let radius = f64::from(body.radius());
            for (index, &spot) in spots.iter().enumerate() {
                assert!(
                    !overlaps(spot, planet, (HALF.0 + radius - 1.0, HALF.1 + radius - 1.0)),
                    "{body:?} armada {index} is on its planet"
                );
                for &other in spots.iter().skip(index.saturating_add(1)) {
                    assert!(
                        !overlaps(spot, other, (HALF.0 * 2.0, HALF.1 * 2.0)),
                        "{body:?} armadas overlap"
                    );
                }
            }
        }
    }

    #[test]
    fn a_lone_armada_waits_between_its_planet_and_the_black_hole() {
        let middle = layout::centre(SIZE);
        let from_middle = |point: crate::pen::Point| {
            (point.across - middle.across).hypot(point.down - middle.down)
        };
        for body in Body::ALL.into_iter().filter(|body| *body != Body::Merge) {
            let mut harbour = Harbour::new([body, Body::Merge].into_iter(), 0.0, SIZE);
            let berth = harbour.take(body);

            let spot = at(body, berth, 0.0, SIZE);

            assert!(
                from_middle(spot) < from_middle(layout::body_at(body, 0.0, SIZE)),
                "{body:?}"
            );
        }
    }
}
