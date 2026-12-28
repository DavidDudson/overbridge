//! The views against the frozen output in tests/golden/*.json.

use std::collections::BTreeMap;

use ob_checkq::estimate::{Eta, Store};
use ob_checkq::predict::Predictor;
use ob_checkq::ticket::{QueueOverrides, Ticket, file_name};
use ob_checks::{
    CheckRow, ChecksView, Move, QueueEstimates, RecentCheck, check_rows, is_queue_order,
    moved_index, moved_overrides, queue_columns, queue_estimates, recent_columns, recent_totals,
    render_checks, render_recent, spread_keys,
};
use ob_table::{SortState, sort_rows};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const COLUMNS: [&str; 12] = [
    "queue",
    "workspace",
    "repo",
    "state",
    "est",
    "eta",
    "command",
    "ended",
    "result",
    "wait",
    "run",
    "context",
];

/// A whole float in the golden reads as the integer.
fn norm(value: Value) -> Value {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(float) if float.fract() == 0.0 && float.abs() < 1e15 => {
                json!(float.to_string().parse::<i64>().unwrap_or_default())
            }
            _ => Value::Number(number),
        },
        Value::Array(items) => Value::Array(items.into_iter().map(norm).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, norm(item)))
                .collect(),
        ),
        Value::Null => Value::Null,
        Value::Bool(flag) => Value::Bool(flag),
        Value::String(text) => Value::String(text),
    }
}

fn golden(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn sort_of(value: &Value) -> Option<SortState> {
    let name = value["column"].as_str()?;
    let column = COLUMNS.iter().copied().find(|id| *id == name)?;

    Some(SortState {
        column,
        desc: value["desc"].as_bool()?,
    })
}

fn sort_at(at: usize, list: &[Option<(&'static str, bool)>]) -> Option<SortState> {
    list.get(at)
        .copied()
        .flatten()
        .map(|(column, desc)| SortState { column, desc })
}

fn tickets(value: &Value) -> Vec<Ticket> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

fn move_of(name: &str) -> Move {
    [
        ("up", Move::Up),
        ("down", Move::Down),
        ("top", Move::Top),
        ("bottom", Move::Bottom),
    ]
    .into_iter()
    .find(|(word, _)| *word == name)
    .map_or(Move::Bottom, |(_, step)| step)
}

fn eta_json(eta: &Eta) -> Value {
    let mut map = serde_json::Map::new();

    for (key, value) in [
        ("startMs", eta.start_ms),
        ("doneMs", eta.done_ms),
        ("runMs", eta.run_ms),
    ] {
        if let Some(ms) = value {
            map.insert(key.to_owned(), json!(ms));
        }
    }

    Value::Object(map)
}

fn names(rows: &[CheckRow]) -> Vec<String> {
    rows.iter().map(|row| file_name(&row.ticket)).collect()
}

fn index(value: &Value) -> usize {
    value
        .as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .unwrap_or(usize::MAX)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

const QUEUE_SORTS: [Option<(&str, bool)>; 6] = [
    None,
    Some(("est", true)),
    Some(("state", false)),
    Some(("workspace", false)),
    Some(("command", true)),
    Some(("eta", false)),
];

fn check_sorts(name: &str, case: &Value, rows: &[CheckRow]) {
    for at in 0..QUEUE_SORTS.len() {
        let sort = sort_at(at, &QUEUE_SORTS);
        let sorted = sort_rows(rows, &queue_columns(), sort);

        assert_eq!(
            json!(names(&sorted)),
            case["sorted"].get(at).cloned().unwrap_or_default(),
            "{name}: sort {at}"
        );
        assert_eq!(
            json!(is_queue_order(sort)),
            case["queueOrder"].get(at).cloned().unwrap_or_default(),
            "{name}: queue order {at}"
        );
    }
}

fn check_frames(name: &str, case: &Value, rows: &[CheckRow], estimates: &QueueEstimates, now: i64) {
    for shot in items(&case["rendered"]) {
        let sort = sort_of(&shot["sort"]);
        let sorted = sort_rows(rows, &queue_columns(), sort);
        let narrow = shot["variant"].as_u64() == Some(1);
        let view = ChecksView {
            selected: usize::from(narrow),
            height: 12,
            width: if narrow { 70 } else { 110 },
            message: if narrow {
                "error: moves are ignored"
            } else {
                ""
            },
            now,
            sort,
            ..ChecksView::default()
        };

        assert_eq!(
            json!(render_checks(&sorted, &view, estimates)),
            shot["lines"],
            "{name}: {sort:?} {narrow}"
        );
    }
}

fn check_moves(name: &str, case: &Value, rows: &[CheckRow], overrides: &QueueOverrides) {
    for step in items(&case["moves"]) {
        let step_move = move_of(step["move"].as_str().unwrap_or_default());
        let moved = moved_overrides(rows, index(&step["selected"]), step_move, overrides);

        assert_eq!(norm(json!(moved)), step["result"], "{name}: move {step}");
    }
}

#[test]
fn the_queue_view_matches_the_golden() {
    let golden = golden(include_str!("golden/queue.json"));
    let now = golden["now"].as_i64().unwrap_or_default();
    let store: Store = serde_json::from_value(golden["store"].clone()).unwrap_or_default();

    for (name, case) in golden["scenarios"].as_object().into_iter().flatten() {
        let running = tickets(&case["running"]);
        let waiting = tickets(&case["waiting"]);
        let overrides: QueueOverrides =
            serde_json::from_value(case["overrides"].clone()).unwrap_or_default();
        let estimates = queue_estimates(
            &running,
            &waiting,
            &Predictor::new(store.clone(), BTreeMap::new(), None),
            now,
            Some(4),
        );
        let etas: BTreeMap<String, Value> = estimates
            .etas
            .iter()
            .map(|(key, eta)| (key.clone(), eta_json(eta)))
            .collect();
        let rows = check_rows(&running, &waiting, &overrides, &estimates);
        let keys: Vec<i64> = rows.iter().map(|row| row.key).collect();

        assert_eq!(norm(json!(etas)), case["etas"], "{name}: etas");
        assert_eq!(
            norm(json!(estimates.clear_ms)),
            case["clearMs"],
            "{name}: clear"
        );
        assert_eq!(norm(json!(keys)), case["keys"], "{name}: keys");
        check_sorts(name, case, &rows);
        check_frames(name, case, &rows, &estimates, now);
        check_moves(name, case, &rows, &overrides);
    }
}

#[test]
fn indexes_and_keys_move_as_the_golden_says() {
    let golden = golden(include_str!("golden/moves.json"));

    for case in items(&golden["index"]) {
        let step = move_of(case["mv"].as_str().unwrap_or_default());
        let to = usize::try_from(case["i"].as_i64().unwrap_or_default())
            .ok()
            .and_then(|at| moved_index(index(&case["len"]), at, step));

        assert_eq!(json!(to), case["to"], "{case}");
    }

    for case in items(&golden["spread"]) {
        let keys: Vec<i64> = serde_json::from_value(case["keys"].clone()).unwrap_or_default();

        assert_eq!(norm(json!(spread_keys(&keys))), case["spread"], "{case}");
    }
}

#[test]
fn the_recent_view_matches_the_golden() {
    let golden = golden(include_str!("golden/recent.json"));
    let now = golden["now"].as_i64().unwrap_or_default();
    let rows: Vec<RecentCheck> = serde_json::from_value(golden["rows"].clone()).unwrap_or_default();
    let sorts = [
        None,
        Some(("run", true)),
        Some(("ended", false)),
        Some(("result", false)),
        Some(("context", true)),
        Some(("wait", false)),
        Some(("command", true)),
    ];

    assert_eq!(json!(recent_totals(&rows)), golden["totals"]);

    for at in 0..sorts.len() {
        let sorted = sort_rows(&rows, &recent_columns(), sort_at(at, &sorts));
        let ended: Vec<u64> = sorted.iter().map(|row| row.record.at).collect();

        assert_eq!(json!(ended), golden["sorted"][at], "sort {at}");
    }

    for shot in items(&golden["rendered"]) {
        let sort = sort_of(&shot["sort"]);
        let sorted = sort_rows(&rows, &recent_columns(), sort);
        let view = if shot["variant"].as_u64() == Some(1) {
            ChecksView {
                window_label: Some("7d"),
                filter_note: "slow > 1m",
                total: Some(7),
                selected: 2,
                height: 8,
                width: 80,
                message: "hello",
                now,
                sort,
                ..ChecksView::default()
            }
        } else {
            ChecksView {
                height: 14,
                width: 120,
                now,
                sort,
                ..ChecksView::default()
            }
        };

        assert_eq!(
            json!(render_recent(&sorted, &view)),
            shot["lines"],
            "{sort:?}"
        );
    }

    let bare = ChecksView {
        height: 6,
        width: 90,
        now,
        ..ChecksView::default()
    };
    let noted = ChecksView {
        filter_note: "slow > 1m",
        total: Some(3),
        ..bare.clone()
    };

    assert_eq!(json!(render_recent(&[], &noted)), golden["empty"]);
    assert_eq!(json!(render_recent(&[], &bare)), golden["emptyAll"]);
}
