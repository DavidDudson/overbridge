use ob_proto::state::State;
use ob_worklist::{FrozenView, age, epoch_ms, frozen_rows, render_frozen};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const GOLDEN: &str = include_str!("golden/frozen.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap_or_default()
}

fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn state() -> State {
    serde_json::from_value(golden().get("state").cloned().unwrap_or_default())
        .unwrap_or_else(|_| State::default())
}

fn lines(value: &Value) -> Vec<String> {
    list(value)
        .iter()
        .map(|line| line.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn now() -> i64 {
    golden()
        .get("now")
        .and_then(Value::as_i64)
        .unwrap_or_default()
}

#[test]
fn iceboxed_workspaces_list_oldest_first() {
    let got: Vec<Value> = frozen_rows(&state())
        .iter()
        .map(|row| json!({ "ws": row.ws, "since": row.since, "claims": row.claims, "dropped": row.dropped, "why": row.why }))
        .collect();

    assert_eq!(got, list(&golden()["rows"]));
}

#[test]
fn ages_round_down() {
    for case in list(&golden()["ages"]) {
        assert_eq!(
            age(case["iso"].as_str().unwrap_or_default(), now()),
            case["out"].as_str().unwrap_or_default(),
            "{case}"
        );
    }
}

#[test]
fn the_view_draws_as_it_did() {
    let rows = frozen_rows(&state());

    for case in list(&golden()["renders"]) {
        let view = &case["view"];
        let size = |name: &str| {
            usize::try_from(view[name].as_u64().unwrap_or_default()).unwrap_or_default()
        };
        let got = render_frozen(
            &rows,
            FrozenView {
                selected: size("selected"),
                offset: size("offset"),
                height: size("height"),
                width: size("width"),
                message: view["message"].as_str().unwrap_or_default(),
                now_ms: now(),
            },
        );

        assert_eq!(got, lines(&case["rows"]), "{view}");
    }

    let empty = render_frozen(
        &[],
        FrozenView {
            selected: 0,
            offset: 0,
            height: 8,
            width: 80,
            message: "",
            now_ms: now(),
        },
    );

    assert_eq!(empty, lines(&golden()["empty"]));
}

#[test]
fn timestamps_with_an_offset_order_by_the_instant_they_name() {
    assert_eq!(
        [
            epoch_ms("2026-01-01T10:00:00+1100"),
            epoch_ms("2026-01-01T09:00:00Z"),
            epoch_ms("soon"),
        ],
        [Some(1_767_222_000_000), Some(1_767_258_000_000), None]
    );
}
