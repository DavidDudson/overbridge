//! The pane's keys against the cases of `test/prs-panel.test.ts` and `splitHeight`/`moveAcross` of `src/prlist-run.ts`.

use ob_prs_cmd::{
    Cursor, Nav, Pair, PrAction, PrRow, Table, WatchMark, WatchStep, action_for_key, key_step,
    move_across, split_height, watch_key_step,
};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

fn row(extra: &serde_json::Value) -> PrRow {
    let mut base = json!({
        "repo": "o/r", "number": 1, "title": "t", "url": "https://github.com/o/r/pull/1", "author": "a",
        "draft": false, "updatedAt": "2026-12-01T00:00:00Z", "ci": "success", "decision": "APPROVED",
        "mergeable": "MERGEABLE", "mergeState": "CLEAN"
    });

    if let (Some(into), Some(from)) = (base.as_object_mut(), extra.as_object()) {
        into.extend(from.clone());
    }

    serde_json::from_value(base).unwrap_or_default()
}

fn find(rows: Vec<PrRow>) -> impl Fn(&str) -> Option<PrRow> {
    move |url| rows.iter().find(|candidate| candidate.url == url).cloned()
}

#[rstest]
#[case("m", json!({}), Some(PrAction::Merge))]
#[case("m", json!({"draft": true}), None)]
#[case("y", json!({"draft": true}), Some(PrAction::Ready))]
#[case("u", json!({"mergeState": "BEHIND"}), Some(PrAction::Update))]
#[case("R", json!({"ci": "failure"}), Some(PrAction::Rerun))]
#[case("A", json!({"autoMerge": true}), Some(PrAction::NoAuto))]
#[case("m", json!({"merged": true}), None)]
fn a_key_acts_only_when_the_stage_allows_it(
    #[case] key: &str,
    #[case] extra: serde_json::Value,
    #[case] want: Option<PrAction>,
) {
    assert_eq!(action_for_key(key, Some(&row(&extra))), want);
    assert_eq!(action_for_key("m", None), None);
}

#[test]
fn a_merge_asks_first_then_y_or_enter_runs_it() {
    let ready = row(&json!({"number": 9, "url": "https://github.com/o/r/pull/9", "head": "abc"}));
    let current = find(vec![ready.clone()]);
    let ask = key_step(None, "m", Some(&ready), false, &current);

    assert_eq!(ask.handled, true);
    assert_eq!(
        ask.pending.as_ref().map(|pick| pick.action),
        Some(PrAction::Merge)
    );
    assert_eq!(
        ask.message.as_deref(),
        Some("merge o/r#9? y/enter to confirm, any other key cancels")
    );
    assert_eq!(ask.run, None);

    for key in ["y", "enter"] {
        let run = key_step(ask.pending.as_ref(), key, Some(&ready), false, &current).run;
        assert_eq!(
            run.map(|step| (step.action, step.row)),
            Some((PrAction::Merge, ready.clone()))
        );
    }

    let other = key_step(ask.pending.as_ref(), "x", Some(&ready), false, &current);
    assert_eq!(
        (
            other.pending,
            other.run,
            other.message.as_deref(),
            other.handled
        ),
        (None, None, Some("cancelled"), true)
    );
}

#[test]
fn the_merge_runs_on_the_row_as_it_is_now_and_not_once_it_left_its_stage() {
    let ready = row(&json!({"number": 9, "url": "https://github.com/o/r/pull/9", "head": "abc"}));
    let ask = key_step(None, "m", Some(&ready), false, &find(vec![ready.clone()]));
    let pushed = PrRow {
        head: Some("def".to_owned()),
        ..ready.clone()
    };
    let moved = key_step(
        ask.pending.as_ref(),
        "y",
        Some(&ready),
        false,
        &find(vec![pushed]),
    );

    assert_eq!(
        moved.run.and_then(|step| step.row.head),
        Some("def".to_owned())
    );

    let failing = PrRow {
        ci: Some("failure".to_owned()),
        ..ready.clone()
    };

    for rows in [vec![failing], vec![]] {
        let stale = key_step(ask.pending.as_ref(), "y", Some(&ready), false, &find(rows));
        assert_eq!(stale.run, None);
        assert_eq!(stale.message.as_deref(), Some("the PR changed; not done"));
    }
}

#[test]
fn y_on_a_draft_marks_it_ready_but_confirms_a_waiting_merge() {
    let draft = row(&json!({"draft": true}));
    let ready = row(&json!({"number": 9, "url": "https://github.com/o/r/pull/9"}));
    let ask = key_step(None, "m", Some(&ready), false, &find(vec![ready.clone()]));

    assert_eq!(
        key_step(None, "y", Some(&draft), false, &find(vec![draft.clone()]))
            .run
            .map(|step| step.action),
        Some(PrAction::Ready)
    );
    assert_eq!(
        key_step(
            ask.pending.as_ref(),
            "y",
            Some(&draft),
            false,
            &find(vec![ready])
        )
        .run
        .map(|step| step.action),
        Some(PrAction::Merge)
    );
}

#[test]
fn a_busy_pane_runs_nothing_and_an_unknown_key_is_left_alone() {
    let behind = row(&json!({"mergeState": "BEHIND"}));
    let current = find(vec![behind.clone()]);

    assert_eq!(
        key_step(None, "u", Some(&behind), false, &current)
            .run
            .map(|step| step.action),
        Some(PrAction::Update)
    );

    let busy = key_step(None, "u", Some(&behind), true, &current);
    assert_eq!(
        (busy.message.as_deref(), busy.handled),
        (Some("busy, try again"), true)
    );
    assert_eq!(
        key_step(None, "m", Some(&row(&json!({}))), true, &current).pending,
        None
    );
    assert_eq!(
        key_step(None, "j", Some(&behind), false, &current).handled,
        false
    );
}

#[test]
fn w_toggles_any_open_row_and_w_wakes_only_a_watched_one() {
    let watched = row(&json!({}));
    let run = |verb: &str, progress: &str| {
        Some(WatchStep::Run {
            args: vec!["watch".to_owned(), verb.to_owned(), "o/r#1".to_owned()],
            progress: progress.to_owned(),
        })
    };

    assert_eq!(
        watch_key_step("w", Some(&watched), None),
        run("toggle", "toggling watch on")
    );
    assert_eq!(
        watch_key_step("W", Some(&watched), Some(WatchMark::Watching)),
        run("wake", "waking the workspace of")
    );
    assert_eq!(
        watch_key_step("W", Some(&watched), None),
        Some(WatchStep::Message(
            "o/r#1 is not watched, so it has no workspace to wake".to_owned()
        ))
    );
    assert_eq!(
        watch_key_step(
            "W",
            Some(&row(&json!({"merged": true}))),
            Some(WatchMark::Watching)
        ),
        None
    );
    assert_eq!(
        watch_key_step("x", Some(&watched), Some(WatchMark::Watching)),
        None
    );
}

const fn pair(prs: usize, reviews: usize) -> Pair {
    Pair { prs, reviews }
}

#[rstest]
#[case(20, pair(5, 5), pair(3, 3), Table::Prs, (5, 15))]
#[case(20, pair(18, 4), pair(3, 3), Table::Prs, (16, 4))]
#[case(20, pair(18, 12), pair(3, 3), Table::Prs, (10, 10))]
#[case(20, pair(4, 30), pair(3, 3), Table::Reviews, (4, 16))]
#[case(5, pair(4, 4), pair(3, 3), Table::Prs, (5, 0))]
#[case(5, pair(4, 4), pair(3, 3), Table::Reviews, (0, 5))]
#[case(10, pair(2, 2), pair(4, 4), Table::Prs, (4, 6))]
fn the_tables_share_the_height(
    #[case] total: usize,
    #[case] need: Pair,
    #[case] min: Pair,
    #[case] focus: Table,
    #[case] want: (usize, usize),
) {
    assert_eq!(split_height(total, need, min, focus), want);
}

#[rstest]
#[case(Nav::Down, Table::Prs, 1, pair(2, 3), (Table::Reviews, 0))]
#[case(Nav::Down, Table::Prs, 0, pair(2, 3), (Table::Prs, 1))]
#[case(Nav::Down, Table::Prs, 1, pair(2, 0), (Table::Prs, 1))]
#[case(Nav::Down, Table::Reviews, 2, pair(2, 3), (Table::Reviews, 2))]
#[case(Nav::Up, Table::Reviews, 0, pair(2, 3), (Table::Prs, 1))]
#[case(Nav::Up, Table::Reviews, 0, pair(0, 3), (Table::Reviews, 0))]
#[case(Nav::Up, Table::Reviews, 2, pair(2, 3), (Table::Reviews, 1))]
#[case(Nav::Top, Table::Reviews, 2, pair(2, 3), (Table::Prs, 0))]
#[case(Nav::Top, Table::Reviews, 2, pair(0, 3), (Table::Reviews, 0))]
#[case(Nav::Bottom, Table::Prs, 0, pair(2, 3), (Table::Reviews, 2))]
#[case(Nav::Bottom, Table::Prs, 0, pair(2, 0), (Table::Prs, 1))]
fn the_cursor_crosses_the_tables_at_their_edges(
    #[case] nav: Nav,
    #[case] focus: Table,
    #[case] selected: usize,
    #[case] lengths: Pair,
    #[case] want: (Table, usize),
) {
    assert_eq!(
        move_across(nav, focus, selected, lengths),
        Cursor {
            focus: want.0,
            selected: want.1
        }
    );
}
