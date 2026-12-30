//! The fleet in motion, through what a painter sees.

use std::time::Duration;

use ob_gui_screensaver::body::Body;
use ob_gui_screensaver::craft::Race;
use ob_gui_screensaver::fleet::{Fleet, Mother, Place, Ship, Status};
use ob_gui_screensaver::sim::{Motion, Sim};
use ob_gui_screensaver::{DrawList, Image, Op, Point, SpriteKey, Sprites, palette};
use ob_proto::gui::{Departure, DepartureOutcome};
use ob_state::Stage;
use rstest::rstest;

const SIZE: (u32, u32) = (640, 360);
const TICK: Duration = Duration::from_millis(50);

fn ship(ws: &str, body: Body) -> Ship {
    Ship {
        ws: ws.to_owned(),
        label: ws.to_owned(),
        race: Race::Tallybacks,
        pods: Vec::new(),
        chevrons: 0,
        stage: Stage::Implement,
        place: Place::At(body),
        status: Status::Working,
        load: Some(80.0),
        problems: 0,
    }
}

const fn fleet(ships: Vec<Ship>) -> Fleet {
    Fleet {
        ships,
        mothers: Vec::new(),
        departures: Vec::new(),
    }
}

fn busy() -> Fleet {
    fleet(vec![
        ship("a", Body::Plan),
        ship("b", Body::Test),
        ship("c", Body::Test),
        Ship {
            pods: vec![Race::Weavers],
            chevrons: 2,
            ..ship("d", Body::Ci)
        },
    ])
}

fn run(sim: &mut Sim, seconds: u32) {
    run_ticks(sim, seconds.saturating_mul(20));
}

fn pixels(sim: &Sim) -> Vec<u8> {
    let mut list = DrawList::default();
    sim.paint(&mut list, &mut Sprites::default());
    let mut image = Image::new(SIZE.0, SIZE.1);
    list.render(&mut image);
    image.rgba().collect()
}

fn hulls(sim: &Sim) -> usize {
    let mut list = DrawList::default();
    sim.paint(&mut list, &mut Sprites::default());
    list.ops()
        .iter()
        .filter(|op| {
            matches!(op, Op::Sprite { sprite, .. } if matches!(sprite.key(), SpriteKey::Craft { .. }))
        })
        .count()
}

/// Where a ship is, or nowhere when it is not drawn.
fn at(sim: &Sim, ws: &str) -> Point {
    sim.ships()
        .find(|spot| spot.ws == ws)
        .map_or(Point::new(f64::NAN, f64::NAN), |spot| spot.at)
}

#[test]
fn the_same_seed_and_fleets_give_the_same_frames() {
    let play = |seed| {
        let mut sim = Sim::new(seed, SIZE, Motion::Full);
        sim.sync(&busy());
        run(&mut sim, 2);
        sim.sync(&fleet(vec![ship("a", Body::Review), ship("b", Body::Test)]));
        run(&mut sim, 3);
        pixels(&sim)
    };
    assert_eq!(play(7), play(7));
    assert_ne!(play(7), play(8));
}

#[test]
fn a_body_comes_and_goes_over_half_a_second_and_the_black_hole_stays() {
    let mut sim = Sim::new(1, SIZE, Motion::Full);
    sim.sync(&fleet(vec![ship("a", Body::Plan)]));
    assert_eq!(
        [Body::Merge, Body::Plan, Body::Review].map(|body| sim.shown(body)),
        [1.0, 1.0, 0.0]
    );

    // heading there is enough
    sim.sync(&fleet(vec![ship("a", Body::Review)]));
    run_ticks(&mut sim, 5);
    let halfway = [Body::Plan, Body::Review].map(|body| (sim.shown(body) * 100.0).round());
    assert_eq!(halfway, [50.0, 50.0]);

    run_ticks(&mut sim, 6);
    assert_eq!(
        [Body::Merge, Body::Plan, Body::Review].map(|body| sim.shown(body)),
        [1.0, 0.0, 1.0]
    );
    sim.sync(&fleet(Vec::new()));
    run(&mut sim, 1);
    assert_eq!(
        [Body::Merge, Body::Review].map(|body| sim.shown(body)),
        [1.0, 0.0]
    );
}

fn run_ticks(sim: &mut Sim, ticks: u32) {
    for _ in 0..ticks {
        sim.step(TICK);
    }
}

#[test]
fn a_moved_craft_flies_round_the_black_hole_to_its_new_body() {
    let mut sim = Sim::new(3, SIZE, Motion::Full);
    sim.sync(&fleet(vec![ship("a", Body::Plan)]));
    let start = at(&sim, "a");
    sim.sync(&fleet(vec![ship("a", Body::Build)]));
    assert_eq!(at(&sim, "a"), start);
    let mut closest = f64::MAX;
    for _ in 0..2400 {
        sim.step(TICK);
        let now = at(&sim, "a");
        closest = closest.min((now.across - 320.0).hypot(now.down - 175.0));
    }
    let spot = sim.ships().next().expect("one ship");
    assert!(spot.arrived, "still under way at {:?}", spot.at);
    assert!(closest > 17.0, "flew through the black hole: {closest}");
}

#[test]
fn craft_sharing_a_body_stay_apart() {
    let mut sim = Sim::new(4, SIZE, Motion::Full);
    sim.sync(&fleet(Vec::new()));
    // all come in from the same spot
    sim.sync(&fleet(vec![
        ship("a", Body::Plan),
        ship("b", Body::Plan),
        ship("c", Body::Plan),
    ]));
    run(&mut sim, 60);
    let spots: Vec<Point> = ["a", "b", "c"].map(|ws| at(&sim, ws)).to_vec();
    for (index, one) in spots.iter().enumerate() {
        for other in spots.iter().skip(index + 1) {
            let gap = (one.across - other.across).hypot(one.down - other.down);
            assert!(gap > 13.0, "{gap} apart");
        }
    }
}

#[test]
fn reduced_motion_holds_one_frame_until_the_fleet_changes() {
    let mut sim = Sim::new(2, SIZE, Motion::Reduced);
    sim.sync(&busy());
    let first = pixels(&sim);
    run(&mut sim, 5);
    assert_eq!(pixels(&sim), first);

    sim.sync(&fleet(vec![ship("a", Body::Review)]));
    let changed = pixels(&sim);
    assert_ne!(changed, first);
    assert_eq!(
        [Body::Plan, Body::Review].map(|body| sim.shown(body)),
        [0.0, 1.0]
    );
    assert!(sim.ships().all(|spot| spot.arrived));
}

#[rstest]
#[case::full_orbits(22, 22, None)]
#[case::one_over(23, 22, Some((23, 1)))]
#[case::many_over(33, 22, Some((33, 11)))]
fn craft_past_two_orbits_become_a_counter(
    #[case] there: u32,
    #[case] drawn: usize,
    #[case] counted: Option<(usize, usize)>,
) {
    let ships = (0..there)
        .map(|index| ship(&format!("w{index}"), Body::CheckQueue))
        .collect();
    let mut sim = Sim::new(5, SIZE, Motion::Full);
    sim.sync(&fleet(ships));
    assert_eq!(hulls(&sim), drawn);
    let crowd = sim
        .crowds()
        .map(|(_, there, hidden)| (there, hidden))
        .next();
    assert_eq!(crowd, counted);
}

#[test]
fn a_freed_seat_takes_a_counted_craft() {
    let crowd = |from: u32| {
        fleet(
            (from..23)
                .map(|index| ship(&format!("w{index}"), Body::CheckQueue))
                .collect(),
        )
    };
    let mut sim = Sim::new(5, SIZE, Motion::Full);
    sim.sync(&crowd(0));
    assert!(sim.ships().all(|spot| spot.ws != "w22"));
    sim.sync(&crowd(1));
    assert!(sim.ships().any(|spot| spot.ws == "w22"));
    assert_eq!(sim.crowds().count(), 0);
}

#[test]
fn escorts_fly_round_their_mother() {
    let mut fleet = fleet(vec![ship("a", Body::Plan), ship("b", Body::Plan)]);
    fleet.mothers = vec![Mother {
        armada: "payouts".to_owned(),
        race: Race::Haulwhales,
        body: Body::Plan,
        escorts: vec!["a".to_owned(), "b".to_owned()],
        finished: false,
    }];
    let mut sim = Sim::new(6, SIZE, Motion::Reduced);
    sim.sync(&fleet);
    let (one, other) = (at(&sim, "a"), at(&sim, "b"));
    let middle = Point::new(
        f64::midpoint(one.across, other.across),
        f64::midpoint(one.down, other.down),
    );
    assert!((one.across - other.across).hypot(one.down - other.down) > 50.0);
    assert_eq!(hulls(&sim), 3);
    fleet.mothers.clear();
    sim.sync(&fleet);
    let alone = at(&sim, "a");
    assert!((alone.across - middle.across).hypot(alone.down - middle.down) > 10.0);
}

#[rstest]
#[case::idle_engines(Some(0.0), Some(90.0))]
#[case::unsampled(None, Some(90.0))]
fn engines_burn_by_cpu(#[case] quiet: Option<f64>, #[case] loud: Option<f64>) {
    let frame = |load| {
        let mut sim = Sim::new(2, SIZE, Motion::Reduced);
        sim.sync(&fleet(vec![Ship {
            load,
            ..ship("a", Body::Build)
        }]));
        pixels(&sim)
    };
    assert_ne!(frame(quiet), frame(loud));
}

#[test]
fn a_ship_holding_for_main_keeps_its_body() {
    let mut sim = Sim::new(2, SIZE, Motion::Full);
    sim.sync(&fleet(vec![ship("a", Body::Ci)]));
    sim.sync(&fleet(vec![Ship {
        place: Place::Hold(Body::Implement),
        ..ship("a", Body::Implement)
    }]));
    run(&mut sim, 1);
    assert_eq!(
        [Body::Ci, Body::Implement].map(|body| sim.shown(body)),
        [1.0, 0.0]
    );
}

fn armada(body: Body) -> Fleet {
    Fleet {
        mothers: vec![Mother {
            armada: "payouts".to_owned(),
            race: Race::Haulwhales,
            body,
            escorts: vec!["a".to_owned()],
            finished: false,
        }],
        ..fleet(vec![ship("a", body)])
    }
}

#[test]
fn a_mother_that_changes_planet_drops_the_berth_a_crowd_pushed_her_to() {
    let mothers = |names: &[&str], body: Body| Fleet {
        mothers: names
            .iter()
            .map(|name| Mother {
                armada: (*name).to_owned(),
                race: Race::Haulwhales,
                body,
                escorts: Vec::new(),
                finished: false,
            })
            .collect(),
        ..fleet(Vec::new())
    };
    // where the frame writes the armada's name
    let named = |sim: &Sim| {
        let mut list = DrawList::default();
        sim.paint(&mut list, &mut Sprites::default());
        list.ops().iter().find_map(|op| {
            let Op::Sprite {
                sprite, left, top, ..
            } = op
            else {
                return None;
            };
            matches!(sprite.key(), SpriteKey::Word { text, .. } if text == "e")
                .then_some((*left, *top))
        })
    };
    let mut moved = Sim::new(6, SIZE, Motion::Reduced);
    moved.sync(&mothers(&["a", "b", "c", "d", "e"], Body::Test));
    moved.sync(&mothers(&["e"], Body::Plan));
    let mut fresh = Sim::new(6, SIZE, Motion::Reduced);
    fresh.sync(&mothers(&["e"], Body::Plan));

    assert!(named(&fresh).is_some());
    assert_eq!(named(&moved), named(&fresh));
}

#[test]
fn a_holding_escort_goes_with_its_mother() {
    let mut sim = Sim::new(6, SIZE, Motion::Full);
    sim.sync(&fleet(vec![ship("a", Body::Ci)]));
    let mut held = armada(Body::Plan);
    held.ships = vec![Ship {
        place: Place::Hold(Body::Plan),
        ..ship("a", Body::Plan)
    }];
    sim.sync(&held);
    run(&mut sim, 1);
    assert_eq!(
        [Body::Ci, Body::Plan].map(|body| sim.shown(body)),
        [0.0, 1.0]
    );
}

#[test]
fn an_escort_is_not_there_before_its_mother() {
    let mut sim = Sim::new(6, SIZE, Motion::Full);
    sim.sync(&armada(Body::Plan));
    sim.sync(&armada(Body::Test));
    let early = (0..60).any(|_| {
        run_ticks(&mut sim, 1);
        sim.ships().any(|spot| spot.arrived)
    });
    assert!(!early);
    run(&mut sim, 60);
    assert!(sim.ships().all(|spot| spot.arrived));
}

/// How far a drawn ship is from the black hole.
fn from_hole(sim: &Sim, ws: &str) -> f64 {
    let spot = at(sim, ws);
    (spot.across - 320.0).hypot(spot.down - 175.0)
}

fn drawn(sim: &Sim, ws: &str) -> bool {
    sim.ships().any(|spot| spot.ws == ws)
}

fn gone(ws: &str, outcome: DepartureOutcome) -> Fleet {
    Fleet {
        departures: vec![Departure {
            ws: ws.to_owned(),
            outcome,
            at_ms: 0,
        }],
        ..fleet(Vec::new())
    }
}

fn with_status(status: Status) -> Ship {
    Ship {
        status,
        ..ship("a", Body::Implement)
    }
}

#[rstest]
#[case::merged(DepartureOutcome::Merged, -1.0)]
#[case::closed(DepartureOutcome::Closed, 1.0)]
#[case::removed(DepartureOutcome::Removed, 0.0)]
fn a_vanished_craft_leaves_by_why_it_left(#[case] outcome: DepartureOutcome, #[case] away: f64) {
    let mut sim = Sim::new(9, SIZE, Motion::Full);
    sim.sync(&fleet(vec![ship("a", Body::Plan)]));
    let start = from_hole(&sim, "a");
    sim.sync(&gone("a", outcome));
    run_ticks(&mut sim, 6);
    if away == 0.0 {
        // half a second of fading, then nothing
        run_ticks(&mut sim, 5);
        assert!(!drawn(&sim, "a"));
        return;
    }
    run(&mut sim, 1);
    assert!((from_hole(&sim, "a") - start) * away > 1.0);
    run(&mut sim, 8);
    assert!(!drawn(&sim, "a"));
}

#[test]
fn merged_work_falls_in_once_and_is_not_replayed() {
    let merged = fleet(vec![with_status(Status::Merged)]);
    let mut late = Sim::new(9, SIZE, Motion::Full);
    late.sync(&merged);
    assert!(!drawn(&late, "a"));

    let mut sim = Sim::new(9, SIZE, Motion::Full);
    sim.sync(&fleet(vec![with_status(Status::Working)]));
    sim.sync(&merged);
    assert!(drawn(&sim, "a"));
    run(&mut sim, 5);
    assert!(!drawn(&sim, "a"));
    sim.sync(&merged);
    assert!(!drawn(&sim, "a"));
}

#[test]
fn a_lost_server_holds_every_craft_still() {
    let mut sim = Sim::new(9, SIZE, Motion::Full);
    sim.sync(&busy());
    sim.lose();
    let held = at(&sim, "a");
    run(&mut sim, 3);
    assert_eq!(at(&sim, "a"), held);
    sim.sync(&busy());
    run(&mut sim, 3);
    assert_ne!(at(&sim, "a"), held);
}

/// Every word the frame writes.
fn words(sim: &Sim) -> Vec<String> {
    let mut list = DrawList::default();
    sim.paint(&mut list, &mut Sprites::default());
    list.ops()
        .iter()
        .filter_map(|op| {
            let Op::Sprite { sprite, .. } = op else {
                return None;
            };
            if let SpriteKey::Word { text, .. } = sprite.key() {
                Some(text.clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn without_labels_a_craft_is_drawn_bare() {
    let shot = |labels: bool, name: &str| {
        let mut sim = Sim::new(9, SIZE, Motion::Reduced).with_labels(labels);
        sim.sync(&fleet(vec![Ship {
            label: name.to_owned(),
            ..ship("a", Body::Plan)
        }]));
        pixels(&sim)
    };
    assert_ne!(shot(true, "2845"), shot(true, "7777"));
    assert_eq!(shot(false, "2845"), shot(false, "7777"));
}

fn loading() -> Sim {
    Sim::new(9, SIZE, Motion::Full)
}

fn empty() -> Sim {
    let mut sim = loading();
    sim.sync(&fleet(Vec::new()));
    sim
}

fn disconnected() -> Sim {
    let mut sim = empty();
    sim.lose();
    sim
}

fn out_of_usage() -> Sim {
    let mut sim = loading();
    sim.sync(&fleet(vec![with_status(Status::OutOfUsage)]));
    sim.set_reset(Some("14-05".to_owned()));
    sim
}

#[rstest]
#[case::loading(loading(), "LISTENING")]
#[case::empty(empty(), "ALL QUIET")]
#[case::disconnected(disconnected(), "NO SIGNAL")]
#[case::out_of_usage(out_of_usage(), "RESETS 14-05")]
fn the_foot_of_the_screen_says_what_it_waits_on(#[case] sim: Sim, #[case] said: &str) {
    assert!(words(&sim).iter().any(|word| word == said));
}

/// How many pixels have the colour, in a still frame of one ship.
fn count(status: Status, colour: palette::Colour) -> usize {
    let mut sim = Sim::new(9, SIZE, Motion::Reduced);
    sim.sync(&fleet(vec![Ship {
        load: None,
        ..with_status(status)
    }]));
    let frame = pixels(&sim);
    let (chunks, _) = frame.as_chunks::<4>();
    chunks
        .iter()
        .filter(|pixel| **pixel == colour.rgba())
        .count()
}

#[rstest]
#[case::needs_you(Status::NeedsYou, palette::AMBER)]
#[case::failing(Status::Failing, palette::RED)]
#[case::conflict(Status::Conflict, palette::PALE_PURPLE)]
#[case::blocked(Status::Blocked, palette::DARK_RED)]
#[case::iceboxed(Status::Iceboxed, palette::ICE)]
fn trouble_is_marked_in_its_colour(#[case] status: Status, #[case] colour: palette::Colour) {
    assert!(count(status, colour) > count(Status::Working, colour));
}

#[rstest]
#[case::idle(Status::Idle, Stage::Implement)]
#[case::needs_you(Status::NeedsYou, Stage::Implement)]
#[case::fixing(Status::Fixing, Stage::CiFix)]
#[case::refuelling(Status::OutOfUsage, Stage::Implement)]
#[case::working(Status::Working, Stage::Implement)]
#[case::mergeable(Status::Waiting, Stage::Mergeable)]
fn a_settled_craft_animates(#[case] status: Status, #[case] stage: Stage) {
    let mut sim = Sim::new(9, SIZE, Motion::Full);
    sim.sync(&fleet(vec![Ship {
        stage,
        ..with_status(status)
    }]));
    let frames: std::collections::BTreeSet<Vec<u8>> = (0..6)
        .map(|_| {
            run(&mut sim, 2);
            pixels(&sim)
        })
        .collect();
    assert_eq!(frames.len(), 6);
}

#[test]
fn a_counted_craft_leaves_unseen() {
    let crowd = |last: Status| {
        fleet(
            (0..23)
                .map(|index| Ship {
                    status: if index == 22 { last } else { Status::Idle },
                    ..ship(&format!("w{index}"), Body::CheckQueue)
                })
                .collect(),
        )
    };
    let mut sim = Sim::new(5, SIZE, Motion::Full);
    sim.sync(&crowd(Status::Idle));
    sim.sync(&crowd(Status::Merged));
    assert!(!drawn(&sim, "w22"));
}
