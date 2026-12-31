//! The server's views mapped to the fleet.

#![expect(
    clippy::expect_used,
    reason = "a view that does not read fails the test"
)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "tables hand each case its JSON"
)]

use std::collections::{BTreeMap, BTreeSet};

use ob_gui_screensaver::body::Body;
use ob_gui_screensaver::craft::Race;
use ob_gui_screensaver::fleet::{Fleet, Place, Ship, Status, Views, fleet, race_of};
use ob_proto::gui::Sidebar;
use ob_proto::gui::check_queue::CheckQueue;
use ob_proto::gui::perf::Procs;
use ob_proto::gui::{Armadas, Departures};
use rstest::rstest;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn read<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("a view")
}

/// A sidebar row at `stage`, with `extra` merged over it.
fn row(stage: &str, extra: Value) -> Value {
    let mut row = json!({
        "ws": "web-1", "agent": { "state": "done" }, "repos": [{ "repo": "web" }],
        "iceboxed": false, "blocked": false,
        "state": {
            "headline": { "key": "rest.idle", "class": "rest", "glyph": "g", "color": "grey", "text": "t" },
            "chips": [], "pending": [],
            "progress": { "cells": [], "current": stage, "mergeable": false, "closed": false, "text": "t", "bar": [] }
        }
    });
    merge(&mut row, extra);
    row
}

fn merge(into: &mut Value, from: Value) {
    match (into, from) {
        (Value::Object(into), Value::Object(from)) => {
            for (key, value) in from {
                merge(into.entry(key).or_insert(Value::Null), value);
            }
        }
        (into, from) => *into = from,
    }
}

fn of(sidebar: Value) -> Fleet {
    let sidebar: Sidebar = read(sidebar);
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: None,
        armadas: None,
        departures: None,
    };
    fleet(&views, &BTreeMap::new())
}

fn only(row: Value) -> Ship {
    of(json!({ "workspaces": [row] })).ships.remove(0)
}

#[rstest]
#[case::plan("plan", Body::Plan)]
#[case::implement("implement", Body::Implement)]
#[case::between_checks("check", Body::Implement)]
#[case::local_review("mob-review", Body::Review)]
#[case::review_fix("review-fix", Body::Review)]
#[case::pr("pr", Body::PullRequest)]
#[case::ci("ci-fix", Body::Ci)]
#[case::ai_review("ai-review", Body::AiReview)]
#[case::human_review("human-fix", Body::HumanReview)]
#[case::mergeable("mergeable", Body::Merge)]
#[case::merged("merged", Body::Merge)]
#[case::unknown("a-later-stage", Body::Implement)]
fn a_stage_has_its_body(#[case] stage: &str, #[case] body: Body) {
    assert_eq!(only(row(stage, json!({}))).place, Place::At(body));
}

#[rstest]
#[case::queued(json!({ "kind": "test", "running": false }), Body::CheckQueue)]
#[case::lint(json!({ "kind": "lint", "running": true }), Body::Lint)]
#[case::types(json!({ "kind": "types", "running": true }), Body::Typecheck)]
#[case::format(json!({ "kind": "format", "running": true }), Body::Format)]
#[case::tests(json!({ "kind": "test", "running": true }), Body::Test)]
#[case::build(json!({ "kind": "build", "running": true }), Body::Build)]
#[case::other(json!({ "kind": "other", "running": true }), Body::Other)]
#[case::deps(json!({ "kind": "deps", "running": true }), Body::Lint)]
#[case::visual(json!({ "kind": "visual", "running": true }), Body::Test)]
#[case::docs(json!({ "kind": "docs", "running": true }), Body::Other)]
fn a_check_takes_the_ship(#[case] check: Value, #[case] body: Body) {
    let ship = only(row("implement", json!({ "state": { "check": check } })));
    assert_eq!(ship.place, Place::At(body));
}

#[rstest]
#[case::iceboxed(json!({ "iceboxed": true }), Place::At(Body::Icebox))]
#[case::closed(json!({ "state": { "progress": { "closed": true } } }), Place::CastOff)]
#[case::syncing(
    json!({ "state": { "progress": { "current": "sync-main", "cells": ["done", "done", "done", "clean", "done", "clean", "done", "running"] } } }),
    Place::Hold(Body::Ci)
)]
#[case::conflict(
    json!({ "state": { "headline": { "key": "failure.conflict" }, "progress": { "cells": ["done", "done", "skipped", "pending", "pending", "pending", "done"] } } }),
    Place::Hold(Body::PullRequest)
)]
fn the_row_moves_or_holds_the_ship(#[case] extra: Value, #[case] place: Place) {
    assert_eq!(only(row("ci", extra)).place, place);
}

/// Every condition at once, then one fewer each time: the first that applies wins.
#[rstest]
#[case(0, Status::Merged)]
#[case(1, Status::Closed)]
#[case(2, Status::Iceboxed)]
#[case(3, Status::NeedsYou)]
#[case(4, Status::Blocked)]
#[case(5, Status::Conflict)]
#[case(6, Status::Fixing)]
#[case(7, Status::Failing)]
#[case(8, Status::OutOfUsage)]
#[case(9, Status::Waiting)]
#[case(10, Status::Working)]
#[case(11, Status::Idle)]
fn the_first_state_that_applies_wins(#[case] dropped: usize, #[case] status: Status) {
    let line = |key: &str| json!({ "key": key, "class": "rest", "glyph": "g", "color": "red", "text": "t" });
    let on = |index: usize| index >= dropped;
    let chips: Vec<Value> = [(5, "failure.conflict"), (6, "fixing.ci"), (7, "failure.ci")]
        .into_iter()
        .filter(|(index, _)| on(*index))
        .map(|(_, key)| line(key))
        .collect();
    let pending = json!([{ "kind": "question", "count": 1, "since": 1 }]);
    let agent = if on(10) { "busy" } else { "done" };
    let mut extra = json!({
        "agent": { "state": agent },
        "iceboxed": on(2),
        "blocked": on(4) && dropped != 2,
        "state": {
            "chips": chips,
            "pending": if on(3) { pending } else { json!([]) },
            "progress": { "current": if on(0) { "merged" } else { "ci" }, "closed": on(1) }
        }
    });
    if on(9) {
        merge(
            &mut extra,
            json!({ "state": { "check": { "kind": "test", "running": false } } }),
        );
    }
    let sidebar = json!({
        "workspaces": [row("ci", extra)],
        "limits": { "fiveHour": { "pct": if on(8) { 100 } else { 99 }, "resetsAt": 1 } }
    });

    assert_eq!(of(sidebar).ships.remove(0).status, status);
}

#[test]
fn a_pin_wins_and_another_repo_changes_no_race() {
    let pins = BTreeMap::from([("web".to_owned(), Race::Stonekin)]);
    assert_eq!(race_of("web", &pins), Race::Stonekin);
    assert_eq!(race_of("web", &BTreeMap::new()), Race::Drifters);
    assert_eq!(race_of("api", &pins), race_of("api", &BTreeMap::new()));
}

#[test]
fn extra_repos_tow_pods_and_stacks_add_chevrons() {
    let repos = json!([
        { "repo": "web", "stack": [1, 2, 3] },
        { "repo": "api" },
        { "repo": "web" }
    ]);
    let ship = only(row("ci", json!({ "repos": repos })));

    assert_eq!(ship.race, race_of("web", &BTreeMap::new()));
    assert_eq!(ship.pods, [race_of("api", &BTreeMap::new())]);
    assert_eq!(ship.chevrons, 2);
}

#[rstest]
#[case::item(json!({ "item": "#12", "title": "secret words" }), "#12")]
#[case::short_name(json!({ "ws": "web-7" }), "web-7")]
#[case::long_name(json!({ "ws": "gh-overbridge-2842" }), "2842")]
#[case::one_long_word(json!({ "ws": "abcdefghijklmnop" }), "abcdefghijkl")]
fn a_label_is_an_item_id_or_a_short_name(#[case] extra: Value, #[case] label: &str) {
    assert_eq!(only(row("ci", extra)).label, label);
}

#[test]
fn admin_and_orchestrator_stay_home_and_iceboxed_and_review_fly() {
    let named = |ws: &str, extra: Value| {
        let mut named = row("ci", extra);
        merge(&mut named, json!({ "ws": ws }));
        named
    };
    let fleet = of(json!({ "workspaces": [
        named("admin", json!({ "admin": true })),
        named("@orchestrator", json!({})),
        named("cold", json!({ "iceboxed": true })),
        named("look", json!({ "review": true })),
    ] }));

    let flying: Vec<&str> = fleet.ships.iter().map(|ship| ship.ws.as_str()).collect();
    assert_eq!(flying, ["cold", "look"]);
}

/// An older server sends rows with no card, and may not serve the newer views.
#[rstest]
#[case::no_queue(json!([]), Body::Implement, Status::Idle)]
#[case::queued(json!([{ "id": "1", "running": false, "check": "c", "repo": "web", "ws": "web-1", "elapsedMs": 1 }]), Body::CheckQueue, Status::Waiting)]
#[case::running(json!([{ "id": "1", "running": true, "check": "c", "repo": "web", "ws": "web-1", "elapsedMs": 1 }]), Body::Other, Status::Working)]
fn a_missing_card_or_view_falls_back(
    #[case] checks: Value,
    #[case] body: Body,
    #[case] status: Status,
) {
    let mut bare = row("ci", json!({}));
    merge(&mut bare, json!({ "state": null }));
    let sidebar: Sidebar = read(json!({ "workspaces": [bare] }));
    let queue: CheckQueue = read(json!({ "checks": checks }));
    let views = Views {
        sidebar: &sidebar,
        queue: Some(&queue),
        procs: None,
        armadas: None,
        departures: None,
    };

    let fleet = fleet(&views, &BTreeMap::new());
    let ship = fleet.ships.first().expect("a ship");

    assert_eq!(
        (ship.place, ship.status, ship.load),
        (Place::At(body), status, None)
    );
    assert!(fleet.mothers.is_empty() && fleet.departures.is_empty());
}

#[test]
fn load_and_departures_come_from_their_views() {
    let sidebar: Sidebar = read(json!({ "workspaces": [row("ci", json!({}))] }));
    let procs: Procs = read(json!({ "groups": [{
        "name": "web-1", "kind": "workspace", "urgent": false, "procs": 2, "cpuPct": 250.0, "rssKb": 1,
        "roots": [], "subagents": []
    }] }));
    let departures: Departures =
        read(json!({ "departures": [{ "ws": "old", "outcome": "merged", "atMs": 5 }] }));
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: Some(&procs),
        armadas: None,
        departures: Some(&departures),
    };

    let fleet = fleet(&views, &BTreeMap::new());

    assert_eq!(fleet.ships.first().and_then(|ship| ship.load), Some(100.0));
    assert_eq!(fleet.departures, departures.departures);
}

#[rstest]
#[case::least_advanced_leads(["running", "running", "running"], Some((Body::Implement, vec!["a", "c"], false)))]
#[case::merged_items_are_passed(["merged", "running", "merged"], Some((Body::Ci, vec!["b"], false)))]
#[case::the_last_merge(["merged", "merged", "dropped"], Some((Body::Merge, vec![], true)))]
#[case::nothing_left(["dropped", "dropped", "dropped"], None)]
fn a_mother_ship_waits_for_the_slowest(
    #[case] statuses: [&str; 3],
    #[case] expected: Option<(Body, Vec<&str>, bool)>,
) {
    let workspaces: Vec<Value> = [("a", "implement"), ("b", "ci"), ("c", "implement")]
        .into_iter()
        .map(|(ws, stage)| row(stage, json!({ "ws": ws })))
        .collect();
    let items: Vec<Value> = ["a", "b", "c"]
        .into_iter()
        .zip(statuses)
        .map(|(ws, status)| {
            json!({ "key": ws, "repo": "web", "id": ws, "title": "t", "status": status, "workspace": ws })
        })
        .collect();
    let sidebar: Sidebar = read(json!({ "workspaces": workspaces }));
    let armadas: Armadas = read(json!({ "armadas": [
        { "name": "night", "mode": "merge", "paused": false, "items": items }
    ] }));
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: None,
        armadas: Some(&armadas),
        departures: None,
    };

    let mother = fleet(&views, &BTreeMap::new()).mothers.pop();

    let got = mother.as_ref().map(|mother| {
        let escorts = mother.escorts.iter().map(String::as_str).collect();
        (mother.body, escorts, mother.finished)
    });
    assert_eq!(got, expected);
}

#[rstest]
#[case::blocked(json!({ "iceboxed": true, "blocked": true }), Status::Blocked)]
#[case::review_to_read(json!({ "group": "review-ready" }), Status::NeedsYou)]
#[case::stuck(json!({ "group": "stuck" }), Status::NeedsYou)]
#[case::mergeable(json!({ "group": "review-ready", "state": { "headline": { "key": "ready.mergeable" } } }), Status::Idle)]
#[case::running_ci(json!({ "state": { "headline": { "key": "run.ci", "class": "running" } } }), Status::Waiting)]
#[case::busy_during_ci(json!({ "agent": { "state": "busy" }, "state": { "headline": { "key": "run.ci", "class": "running" } } }), Status::Working)]
fn the_server_row_says_what_holds_the_ship(#[case] extra: Value, #[case] status: Status) {
    assert_eq!(only(row("ci", extra)).status, status);
}

#[test]
fn a_mother_ship_ranks_a_syncing_item_by_the_stage_it_reached() {
    let syncing = json!({ "ws": "a", "state": { "progress": { "cells": ["done", "done", "done", "clean", "done", "clean", "done"] } } });
    let workspaces = [
        row("sync-main", syncing),
        row("human-review", json!({ "ws": "b" })),
    ];
    let items: Vec<Value> = ["a", "b"]
        .into_iter()
        .map(|ws| {
            json!({ "key": ws, "repo": "web", "id": ws, "title": "t", "status": "pr-open", "workspace": ws })
        })
        .collect();
    let sidebar: Sidebar = read(json!({ "workspaces": workspaces }));
    let armadas: Armadas = read(json!({ "armadas": [
        { "name": "night", "mode": "merge", "paused": false, "items": items }
    ] }));
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: None,
        armadas: Some(&armadas),
        departures: None,
    };

    let mother = fleet(&views, &BTreeMap::new())
        .mothers
        .pop()
        .expect("a mother ship");

    assert_eq!(
        (mother.body, mother.escorts),
        (Body::PullRequest, vec!["a".to_owned()])
    );
}

/// A fleet of one workspace for each armada, every one of them on the `web` repo.
fn armadas_on_one_repo(names: &[&str]) -> Fleet {
    let rows: Vec<Value> = names
        .iter()
        .map(|name| {
            row(
                "implement",
                json!({ "ws": name, "repos": [{ "repo": "web" }] }),
            )
        })
        .collect();
    let armadas: Vec<Value> = names
        .iter()
        .map(|name| {
            json!({ "name": name, "mode": "merge", "paused": false, "items": [
                { "key": name, "repo": "web", "id": name, "title": "t", "status": "running", "workspace": name }
            ] })
        })
        .collect();
    let sidebar: Sidebar = read(json!({ "workspaces": rows }));
    let armadas: Armadas = read(json!({ "armadas": armadas }));
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: None,
        armadas: Some(&armadas),
        departures: None,
    };
    fleet(&views, &BTreeMap::new())
}

#[test]
fn each_armada_flies_its_own_race_and_its_craft_with_it() {
    let fleet = armadas_on_one_repo(&["g", "b", "c", "d", "e", "f", "a"]);

    let flown: BTreeSet<&str> = fleet
        .mothers
        .iter()
        .map(|mother| mother.race.name())
        .collect();
    assert_eq!(flown.len(), 7);
    // the first by name gets the repo's own race
    let first = fleet.mothers.iter().find(|mother| mother.armada == "a");
    assert_eq!(first.map(|mother| mother.race), Some(Race::Drifters));
    for mother in &fleet.mothers {
        let ship = fleet.ships.iter().find(|ship| ship.ws == mother.armada);
        assert_eq!(ship.map(|ship| ship.race), Some(mother.race));
    }
}

#[test]
fn past_seven_armadas_no_race_is_flown_a_third_time_before_all_fly_twice() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];

    let fleet = armadas_on_one_repo(&names);

    let flown_by_race = Race::ALL.map(|race| {
        fleet
            .mothers
            .iter()
            .filter(|mother| mother.race == race)
            .count()
    });
    assert_eq!(flown_by_race.iter().sum::<usize>(), 9);
    assert_eq!(flown_by_race.iter().filter(|&&count| count == 2).count(), 2);
}

#[rstest]
#[case::dropped_by_the_first("dropped", "running", "b")]
#[case::open_beats_merged("merged", "running", "b")]
#[case::merged_keeps_its_armada("running", "merged", "a")]
#[case::first_by_name("running", "running", "a")]
fn a_workspace_two_armadas_hold_flies_one_of_them(
    #[case] in_a: &str,
    #[case] in_b: &str,
    #[case] flown: &str,
) {
    let item = |status: &str| json!({ "key": "k", "repo": "web", "id": "1", "title": "t", "status": status, "workspace": "w" });
    let sidebar: Sidebar = read(json!({ "workspaces": [row("implement", json!({ "ws": "w" }))] }));
    let armadas: Armadas = read(json!({ "armadas": [
        { "name": "a", "mode": "merge", "paused": false, "items": [item(in_a)] },
        { "name": "b", "mode": "merge", "paused": false, "items": [item(in_b)] }
    ] }));
    let views = Views {
        sidebar: &sidebar,
        queue: None,
        procs: None,
        armadas: Some(&armadas),
        departures: None,
    };

    let fleet = fleet(&views, &BTreeMap::new());

    // the first armada by name takes the race `web` likes
    let liked = race_of("web", &BTreeMap::new());
    assert_eq!(liked, Race::Drifters);
    let flies_it = fleet.ships.first().map(|ship| ship.race == liked);
    assert_eq!(flies_it, Some(flown == "a"));
}
