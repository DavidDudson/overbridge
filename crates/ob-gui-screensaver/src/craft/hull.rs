//! The mother ships, drawn by rule. `along` runs from stern to nose, `out` from the keel, and `gait` is -1, 0 or 1
//! as legs, claws and tentacles move. Each part answers for its own pixels; the first to answer wins.

#![expect(
    clippy::float_cmp,
    reason = "along, out and gait are whole numbers, compared to whole numbers"
)]

use std::f64::consts::PI;

use super::{Race, Tone};
use crate::pen::Point;

pub(super) fn tone(race: Race, along: f64, out: f64, gait: f64) -> Tone {
    let at = Point::new(along, out);
    match race {
        Race::Tallybacks => tallyback(at, gait),
        Race::Wardclaws => wardclaw(at, gait),
        Race::Weavers => weaver(at, gait),
        Race::Haulwhales => haulwhale(at, gait),
        Race::Drifters => drifter(at, gait),
        Race::Quillwings => quillwing(at, gait),
        Race::Stonekin => stonekin(at).or_else(|| Some(prow(at, gait))),
    }
    .unwrap_or_default()
}

/// The tone of the first rule that holds.
fn first<const N: usize>(rules: [(bool, Tone); N], or: Tone) -> Tone {
    rules
        .into_iter()
        .find(|rule| rule.0)
        .map_or(or, |rule| rule.1)
}

/// Below 1 inside the ellipse on the keel at `middle`.
fn oval(at: Point, middle: f64, long: f64, beam: f64) -> f64 {
    [(at.across - middle) / long, at.down / beam]
        .into_iter()
        .map(|part| part.powi(2))
        .sum()
}

/// Distance to the line between two points.
fn near(at: Point, from: (f64, f64), to: (f64, f64)) -> f64 {
    let line = [to.0 - from.0, to.1 - from.1];
    let spot = [at.across - from.0, at.down - from.1];
    let dot =
        |one: [f64; 2], two: [f64; 2]| one.iter().zip(two).map(|(one, two)| one * two).sum::<f64>();
    let part = (dot(spot, line) / dot(line, line).max(1.0)).clamp(0.0, 1.0);
    let [run, rise] = line;
    let [across, down] = spot;
    (across - run * part).hypot(down - rise * part)
}

fn distance(at: Point, across: f64, down: f64) -> f64 {
    (at.across - across).hypot(at.down - down)
}

/// The gait of every other leg.
fn alternate(index: u8, gait: f64) -> f64 {
    if index % 2 == 1 { gait } else { -gait }
}

fn tallyback(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    if along < 5.0 && out > 2.0 && out < 8.0 {
        return Some(first([(along == 2.0, Tone::Dark)], Tone::Deep));
    }
    tallyback_body(at)
        .or_else(|| tallyback_neck(at))
        .or_else(|| {
            let knee = (53.0, 7.5 + gait * 0.7);
            let feeler = near(at, (50.0, 4.0), knee) < 0.8 || near(at, knee, (54.0, 4.0)) < 0.7;
            feeler.then_some(Tone::Dark)
        })
        .or_else(|| {
            (0_u8..3).find_map(|leg| {
                let hip = 12.0 + f64::from(leg) * 12.0;
                let sway = alternate(leg, gait);
                let knee = (hip - 2.0 + sway, 15.0);
                match () {
                    () if near(at, (hip, 11.0), knee) < 0.9 => Some(Tone::Dark),
                    () if near(at, knee, (hip + 3.0 + sway * 1.6, 17.0)) < 0.7 => Some(Tone::Deep),
                    () => None,
                }
            })
        })
}

fn tallyback_body(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let head = oval(at, 48.0, 5.0, 5.5);
    if head <= 1.0 {
        return Some(first(
            [
                (along > 49.0 && out < 4.0, Tone::Glass),
                (head > 0.72 || out == 0.0, Tone::Dark),
            ],
            Tone::Second,
        ));
    }
    let shell = oval(at, 22.0, 19.0, 13.0);
    let band = (along + out * out * 0.045) % 7.0;
    let vent = out > 7.0 && out < 11.0 && band > 2.9 && band < 6.0;
    (shell <= 1.0).then(|| {
        first(
            [
                (shell > 0.93, Tone::Dark),
                (out == 0.0, Tone::Deep),
                (out == 1.0, Tone::Second),
                (band < 1.0, Tone::Dark),
                (band < 2.0, Tone::Light),
                (out == 5.0 && (4.0..5.0).contains(&band), Tone::State),
                (vent && out == 9.0 && band < 5.0, Tone::Light),
                (vent, Tone::Accent),
                (shell > 0.74, Tone::Second),
            ],
            Tone::Main,
        )
    })
}

fn tallyback_neck(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let neck = oval(at, 41.0, 6.0, 9.0);
    (neck <= 1.0).then(|| {
        first(
            [
                (neck > 0.8, Tone::Dark),
                (out == 0.0, Tone::Deep),
                (along == 41.0, Tone::Dark),
                (out == 4.0 && along == 43.0, Tone::State),
                (along == 38.0 || out > 5.0, Tone::Second),
            ],
            Tone::Main,
        )
    })
}

fn wardclaw(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    if along < 5.0 && out > 1.0 && out < 7.0 {
        return Some(first([(along == 2.0, Tone::Dark)], Tone::Deep));
    }
    if along > 29.0 && along < 36.0 && (out == 3.0 || out == 4.0) {
        return Some(first([(along > 33.0, Tone::Glass)], Tone::Dark));
    }
    wardclaw_shell(at)
        .or_else(|| wardclaw_claw(at, gait))
        .or_else(|| {
            (0_u8..3).find_map(|leg| {
                let hip = f64::from(leg) * 6.0;
                let foot = (3.0 + hip + alternate(leg, gait), 15.0);
                (near(at, (6.0 + hip, 9.0), foot) < 0.8)
                    .then(|| first([(out > 13.0, Tone::Deep)], Tone::Dark))
            })
        })
}

fn wardclaw_shell(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let shell = oval(at, 17.0, 15.0, 12.5);
    if shell > 1.0 {
        return None;
    }
    let core = distance(at, 15.0, 0.0);
    let turn = out.atan2(along - 17.0);
    let emblem = core < 3.6 || (along > 15.0 && along < 23.0 && out < 2.0 + (along - 15.0) * 0.15);
    let heart = core < 1.6 || (along > 16.0 && along < 21.0 && out < 1.0);
    Some(first(
        [
            (along > 28.0 && out < 3.0, Tone::Glass),
            (shell > 0.92, Tone::Dark),
            (emblem && heart, Tone::Deep),
            (emblem, Tone::Accent),
            (core < 4.7 || (shell > 0.7 && shell < 0.78), Tone::Dark),
            (
                shell >= 0.78 && (turn * 5.0).floor().rem_euclid(2.0) == 1.0,
                Tone::Second,
            ),
            (shell >= 0.78, Tone::Main),
            (
                shell > 0.5 && shell < 0.6 && (turn * 6.0).floor() % 3.0 == 1.0,
                Tone::State,
            ),
            (shell < 0.34, Tone::Light),
            (out == 0.0, Tone::Dark),
        ],
        Tone::Main,
    ))
}

fn wardclaw_claw(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let level = 10.0 + gait * 1.1;
    let claw = ((along - 39.0) / 16.0).powi(2) + ((out - level) / 8.0).powi(2);
    let mouth = (out < level - 1.0 && along < 52.0) || (along > 50.0 && out < level - 5.0);
    (claw <= 1.06 && claw > 0.4 && !mouth).then(|| {
        first(
            [
                (claw > 0.92, Tone::Dark),
                (claw < 0.52 && along % 3.0 == 0.0, Tone::Light),
                (claw < 0.52, Tone::Second),
                ((along + 1.0) % 7.0 == 0.0, Tone::Dark),
                (claw < 0.7, Tone::Main),
                (out > level + 3.0 && along % 7.0 == 3.0, Tone::Accent),
            ],
            Tone::Second,
        )
    })
}

fn weaver(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    if along < 4.0 && out > 1.0 && out < 6.0 {
        return Some(first([(along == 1.0, Tone::Dark)], Tone::Deep));
    }
    weaver_abdomen(at)
        .or_else(|| weaver_head(at))
        .or_else(|| {
            (near(at, (45.0, 3.0), (50.0, 2.0)) < 0.9)
                .then(|| first([(along > 48.0, Tone::Light)], Tone::Dark))
        })
        .or_else(|| (along > 27.0 && along < 31.0 && out < 3.0).then_some(Tone::Dark))
        .or_else(|| {
            (0_u8..4).find_map(|leg| {
                let step = f64::from(leg);
                let sway = alternate(leg, gait) * 1.4;
                let hip = (32.0 + step * 3.0, 6.0);
                let knee = (24.0 + step * 9.0 + sway, 13.0);
                let foot = (15.0 + step * 13.0 + sway * 1.6, 20.0);
                match () {
                    () if distance(at, knee.0, knee.1) < 1.3 => Some(Tone::Second),
                    () if near(at, hip, knee) < 1.0 => Some(Tone::Dark),
                    () if near(at, knee, foot) < 0.75 => Some(Tone::Deep),
                    () => None,
                }
            })
        })
}

fn weaver_abdomen(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let abdomen = oval(at, 16.0, 14.0, 12.5);
    if abdomen > 1.0 {
        return None;
    }
    let core = distance(at, 16.0, 0.0);
    let turn = out.atan2(along - 16.0) * 7.0 / PI;
    let off = (along - 16.0).abs();
    Some(first(
        [
            (abdomen > 0.92, Tone::Dark),
            (out <= off * 0.7 && off < 6.0, Tone::Accent),
            (
                (core - 7.0).abs() < 0.55 || (core - 10.5).abs() < 0.55,
                Tone::Second,
            ),
            (core > 5.0 && ((turn % 1.0) - 0.5).abs() < 0.1, Tone::Second),
            (
                core > 8.0 && core < 9.4 && turn.floor() % 2.0 == 1.0,
                Tone::State,
            ),
            (abdomen < 0.35, Tone::Light),
        ],
        Tone::Main,
    ))
}

fn weaver_head(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let head = oval(at, 37.0, 10.0, 7.5);
    let eyes = ((along == 44.0 || along == 43.0) && out < 2.0)
        || (along == 42.0 && (out == 3.0 || out == 4.0))
        || (along == 45.0 && out == 2.0);
    (head <= 1.0).then(|| {
        first(
            [
                (eyes, Tone::Glass),
                (head > 0.82 || out == 0.0, Tone::Dark),
                (along == 33.0 && out == 3.0, Tone::State),
                ((along - out) % 6.0 == 0.0, Tone::Dark),
                (head < 0.4, Tone::Main),
            ],
            Tone::Second,
        )
    })
}

fn haulwhale(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let girth = if (6.0..=57.0).contains(&along) {
        12.8 * (PI * ((along - 5.0) / 53.0).powf(0.75))
            .sin()
            .max(0.0)
            .sqrt()
    } else {
        0.0
    };
    let fluke = out - (12.0 - along) * (1.05 + gait * 0.08) - 1.5;
    if along < 12.0 && out > 2.0 && fluke > 0.0 && fluke < 5.0 - (12.0 - along) * 0.1 {
        return Some(first(
            [(fluke < 1.2, Tone::Second), (fluke > 3.2, Tone::Deep)],
            Tone::Dark,
        ));
    }
    if out <= girth {
        return haulwhale_body(at, girth).or_else(|| Some(haulwhale_hide(at, girth)));
    }
    let past = out - girth;
    let fin = along > 26.0 - past * 1.4 + gait * 0.4
        && along < 35.0 - past * 1.9
        && past < 6.0
        && along > 20.0;
    fin.then(|| {
        first(
            [
                (past > 4.0, Tone::Deep),
                (along < 28.0 - past * 1.4, Tone::Second),
            ],
            Tone::Dark,
        )
    })
}

fn haulwhale_body(at: Point, girth: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    if along > 46.0 && along < 50.0 && (out == 6.0 || out == 7.0) {
        return Some(first(
            [(along == 47.0 && out == 7.0, Tone::Light)],
            Tone::Glass,
        ));
    }
    if out > girth - 1.2 {
        return Some(Tone::Dark);
    }
    (along > 14.0 && along < 39.0 && out > 3.0 && out < 10.0).then(|| cargo(at))
}

/// The containers slung along a Haulwhale's flank.
fn cargo(at: Point) -> Tone {
    let (along, out) = (at.across, at.down);
    let slat = (along - 15.0) % 6.0;
    let bay = ((along - 15.0) / 6.0).floor();
    let tier = f64::from(u8::from(out > 6.0));
    let kind = (bay + tier * 2.0) % 4.0;
    first(
        [
            (
                slat == 5.0 || out == 4.0 || (out == 9.0 && slat > 4.0),
                Tone::Deep,
            ),
            (out == 7.0, Tone::Deep),
            (slat == 2.0 && (out == 6.0 || out == 9.0), Tone::State),
            (slat == 2.0, Tone::Dark),
            (kind == 0.0, Tone::Accent),
            (kind == 1.0, Tone::CargoGreen),
            (kind == 2.0, Tone::CargoGold),
        ],
        Tone::Second,
    )
}

fn haulwhale_hide(at: Point, girth: f64) -> Tone {
    let (along, out) = (at.across, at.down);
    first(
        [
            (out == 9.0 && along > 45.0 && along < 55.0, Tone::Dark),
            (
                along > 41.0 && out < 6.0 && out % 2.0 == 1.0 && along < 55.0,
                Tone::Second,
            ),
            (along > 39.0 && along < 42.0 && out == 0.0, Tone::Deep),
            (out == 3.0 && along > 13.0 && along < 40.0, Tone::Second),
            (
                out > girth - 3.0 && along % 4.0 == 1.0 && along > 15.0 && along < 44.0,
                Tone::State,
            ),
            (out < 3.0, Tone::Light),
            (out < 6.0 || (along > 40.0 && out < 9.0), Tone::Main),
        ],
        Tone::Second,
    )
}

fn drifter(at: Point, gait: f64) -> Option<Tone> {
    drifter_bell(at)
        .or_else(|| {
            let (along, out) = (at.across, at.down);
            let edge = 1.3 + (along * 0.5 + gait * 1.2).sin() * 0.9;
            (along > 12.0 && along < 27.0 && out <= edge)
                .then(|| first([(out > edge - 1.0, Tone::Dark)], Tone::Second))
        })
        .or_else(|| tentacle(at, gait))
}

fn drifter_bell(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let bell = oval(at, 38.0, 18.0, 16.0);
    if bell > 1.0 || along <= 26.0 {
        return None;
    }
    let core = (along - 39.0).hypot((out - 5.0) * 1.1);
    let turn = out.atan2(along - 34.0) * 8.0 / PI;
    Some(first(
        [
            (along > 51.0 && out < 4.0, Tone::Glass),
            (bell > 0.93, Tone::Dark),
            (along < 29.0 && out % 5.0 < 3.0, Tone::Second),
            (along < 29.0, Tone::Deep),
            (along == 30.0, Tone::Dark),
            (along == 32.0 && out % 4.0 == 1.0, Tone::State),
            (core < 4.0 && core > 2.5, Tone::Accent),
            (core <= 2.5, Tone::Light),
            (along < 46.0 && out < 1.0, Tone::Accent),
            (bell > 0.75, Tone::Second),
            (
                ((turn % 1.0) - 0.5).abs() < 0.07 && bell > 0.3,
                Tone::Second,
            ),
            (bell < 0.38, Tone::Light),
        ],
        Tone::Main,
    ))
}

fn tentacle(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    [(5.0, 3.0), (9.0, 0.0), (12.0, 5.0), (15.0, 9.0)]
        .into_iter()
        .filter(|&(_, tip)| along >= tip && along < 27.0)
        .find_map(|(root, _)| {
            let wave = (along * 0.38 + root + gait * 1.1).sin();
            let line = root + wave * 1.7 * (1.0 - along / 32.0);
            let thick = if along > 17.0 { 1.0 } else { 0.6 };
            ((out - line).abs() < thick).then(|| {
                first(
                    [
                        ((along + root) % 6.0 == 0.0, Tone::Second),
                        (along > 14.0, Tone::Dark),
                    ],
                    Tone::Deep,
                )
            })
        })
}

fn quillwing(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    quill_spine(at)
        .or_else(|| quill_wing(at, gait))
        .or_else(|| {
            let pod = ((along - 12.0) / 9.5).powi(2) + ((out - 7.0) / 7.0).powi(2);
            (out > 2.0 && pod <= 1.0).then(|| {
                first(
                    [
                        (pod > 0.85, Tone::Deep),
                        (out % 3.0 == 1.0 && along % 6.0 != 0.0, Tone::Dark),
                    ],
                    Tone::Second,
                )
            })
        })
        .or_else(|| {
            let past = out - (3.0 + (along - 47.0) * 0.85 + gait * 0.5);
            match () {
                () if along <= 47.0 => None,
                () if past.abs() < 0.6 => Some(Tone::Dark),
                () if along % 2.0 == 0.0 && past.abs() < 1.8 => Some(Tone::Deep),
                () => None,
            }
        })
}

fn quill_spine(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    (oval(at, 27.0, 26.0, 4.2) <= 1.0).then(|| {
        first(
            [
                (along > 47.0 && out > 0.0 && out < 3.0, Tone::Glass),
                (out > 2.6, Tone::Dark),
                (out == 0.0 && along > 6.0 && along < 44.0, Tone::Accent),
                (out == 0.0, Tone::Second),
                (
                    along % 6.0 == 2.0 && out == 2.0 && along < 45.0,
                    Tone::State,
                ),
                (along % 6.0 == 5.0, Tone::Second),
            ],
            Tone::Main,
        )
    })
}

fn quill_wing(at: Point, gait: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let lead = 37.0 - (out - 3.0) * (0.95 + gait * 0.16 * 0.3);
    let back = 17.0 - (out - 3.0) * 0.15 + if out > 15.0 { (out - 15.0) * 0.8 } else { 0.0 };
    let knot = distance(at, 21.0, 12.0);
    let rib = ((along - 28.0 + (out - 3.0) * 0.6) % 5.0).abs() < 0.6;
    (out > 2.0 && along <= lead && along >= back && out < 22.0).then(|| {
        first(
            [
                (along > lead - 1.7, Tone::Light),
                (knot < 1.4, Tone::Glass),
                (knot < 2.7, Tone::Accent),
                (knot < 3.7, Tone::Light),
                (along < back + 1.0 && out % 2.0 != 0.0, Tone::Deep),
                (along < back + 1.0, Tone::Dark),
                (rib || out > 17.0, Tone::Dark),
                (knot < 5.6, Tone::Main),
            ],
            Tone::Second,
        )
    })
}

/// How far a Stonekin pixel is from the middle of the rock, below 1 inside its knobbly edge.
fn rock(at: Point) -> f64 {
    let turn = at.down.atan2(at.across - 24.0);
    let knobs = 1.0
        + 0.09 * (turn * 5.0).sin()
        + 0.06 * (turn * 9.0 + 1.0).sin()
        + 0.03 * (turn * 17.0).sin();
    oval(at, 24.0, 20.0, 14.0) / knobs / knobs
}

/// Everything behind the prow.
fn stonekin(at: Point) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    if along < 6.0 && out > 2.0 && out < 10.0 {
        return Some(first(
            [
                (along == 1.0 || along == 4.0, Tone::Dark),
                (out == 6.0, Tone::Accent),
            ],
            Tone::Deep,
        ));
    }
    if along > 43.0 {
        return None;
    }
    if along > 40.0 && out < 8.0 {
        return Some(first([(along == 41.0, Tone::Accent)], Tone::Dark));
    }
    let body = rock(at);
    if body > 1.0 {
        return Some(first(
            [
                (out > 12.0 && along == 27.0 && out < 18.0, Tone::Dark),
                (out == 17.0 && (along - 27.0).abs() < 3.0, Tone::Second),
            ],
            Tone::Clear,
        ));
    }
    Some(
        stonekin_works(at, body)
            .or_else(|| crater(at))
            .unwrap_or_else(|| strata(at)),
    )
}

/// The windows, seams and machinery cut into the rock.
fn stonekin_works(at: Point, body: f64) -> Option<Tone> {
    let (along, out) = (at.across, at.down);
    let seam = out == 5.0 && along > 5.0 && along < 37.0;
    let works = out < 4.0 && along > 17.0 && along < 31.0;
    let rules = [
        (along > 36.0 && along < 41.0 && out < 3.0, Tone::Glass),
        (body > 0.92, Tone::Dark),
        (seam && along % 8.0 == 0.0, Tone::Deep),
        (
            seam || ((along == 16.0 || along == 32.0) && out < 5.0),
            Tone::Accent,
        ),
        (
            works && (out == 3.0 || (along - 18.0) % 4.0 == 3.0),
            Tone::Deep,
        ),
        (
            works && out == 1.0 && (along - 18.0) % 4.0 == 1.0,
            Tone::State,
        ),
        (works, Tone::Dark),
    ];
    rules.into_iter().find(|rule| rule.0).map(|rule| rule.1)
}

fn crater(at: Point) -> Option<Tone> {
    [(11.0, 10.0, 2.8), (34.0, 9.0, 2.4), (23.0, 11.0, 1.7)]
        .into_iter()
        .find_map(|(across, down, size)| {
            let from = distance(at, across, down);
            match () {
                () if from < size => Some(first([(at.across < across, Tone::Deep)], Tone::Dark)),
                () if from < size + 1.0 => {
                    Some(first([(at.across > across, Tone::Light)], Tone::Dark))
                }
                () => None,
            }
        })
}

fn strata(at: Point) -> Tone {
    let (along, out) = (at.across, at.down);
    let grain = (along * 0.5 + out * 0.7).sin() + (out * 0.55 - along * 0.33 + 1.0).sin();
    first(
        [
            (
                out == 8.0 && along % 6.0 == 1.0 && along > 13.0 && along < 34.0,
                Tone::State,
            ),
            (grain > 1.35, Tone::Light),
            (grain > 0.2, Tone::Main),
            (grain > -1.75, Tone::Second),
        ],
        Tone::Dark,
    )
}

fn prow(at: Point, gait: f64) -> Tone {
    let (along, out) = (at.across, at.down);
    if along <= 43.0 || out > (58.0 - along) * 0.52 {
        return Tone::Clear;
    }
    let drill = ((along + out + (gait + 1.0) * 2.0) % 5.0 + 5.0) % 5.0;
    first(
        [
            (along < 46.0 || drill < 2.0, Tone::Deep),
            (out < 2.0, Tone::Light),
        ],
        Tone::Second,
    )
}
