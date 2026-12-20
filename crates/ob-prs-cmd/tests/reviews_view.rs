//! The reviews table against what `src/reviews-view.ts` drew for the same rows and sizes.

use std::collections::{BTreeSet, HashMap, HashSet};

use ob_decor::{Badge, ListDecor, RowDecor};
use ob_prs_cmd::{
    PrRow, ReviewsState, SortMode, ViewState, Watch, WatchEntry, WatchMark, WsCell, fold_stacks,
    reviews_animated as animated, reviews_line_count as line_count, reviews_order as order,
    reviews_render as render, reviews_scroll as scroll,
};
use ob_termtext::Color;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn number(value: &Value, key: &str) -> usize {
    usize::try_from(value[key].as_u64().unwrap_or(0)).unwrap_or(0)
}

fn watch_of(value: &Value) -> Option<Watch> {
    let found = value.get("watch").filter(|found| !found.is_null())?;
    let marks = found["marks"]
        .as_object()?
        .iter()
        .filter_map(|(url, mark)| {
            let mark = match mark.as_str()? {
                "watching" => WatchMark::Watching,
                "paused" => WatchMark::Paused,
                _ => WatchMark::Stuck,
            };

            Some((url.clone(), mark))
        })
        .collect();
    let entries = found["entries"]
        .as_array()?
        .iter()
        .filter_map(|pair| {
            let entry = &pair[1];

            Some((
                pair[0].as_str()?.to_owned(),
                WatchEntry {
                    since: text(entry, "since").unwrap_or_default(),
                    paused: text(entry, "paused"),
                    failure: text(entry, "failure"),
                    failed_at: text(entry, "failedAt"),
                    fired_at: text(entry, "firedAt"),
                    fired_for: text(entry, "firedFor"),
                },
            ))
        })
        .collect();

    Some(Watch {
        marks,
        checked_at: found["checkedAt"].as_i64(),
        entries,
    })
}

fn workspaces_of(value: &Value) -> HashMap<String, WsCell> {
    value["workspaces"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(url, found)| {
            (
                url.clone(),
                WsCell {
                    ws: text(found, "ws").unwrap_or_default(),
                    digit: found["digit"].as_u64(),
                    state: text(found, "state"),
                    glyph: text(found, "glyph").unwrap_or_default(),
                    iceboxed: found["iceboxed"].as_bool().unwrap_or(false),
                    asleep: found["asleep"].as_bool().unwrap_or(false),
                    watch_turn: found["watchTurn"].as_bool().unwrap_or(false),
                },
            )
        })
        .collect()
}

fn decor_of(value: &Value) -> Option<ListDecor> {
    let found = value.get("decor").filter(|found| !found.is_null())?;

    Some(ListDecor {
        columns: found["columns"]
            .as_array()?
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect(),
        rows: found["rows"]
            .as_object()?
            .iter()
            .map(|(url, row)| {
                let badges = row["badges"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|badge| Badge {
                        text: text(badge, "text").unwrap_or_default(),
                        color: badge["color"].as_str().and_then(Color::from_name),
                    })
                    .collect();
                let fields = row["fields"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(name, said)| {
                        (name.clone(), said.as_str().unwrap_or_default().to_owned())
                    })
                    .collect();

                (url.clone(), RowDecor { badges, fields })
            })
            .collect(),
    })
}

#[test]
fn draws_as_the_typescript_does() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("golden/reviews_view.json")).expect("golden parses");

    for case in cases {
        let name = case["name"].as_str().unwrap_or_default();
        let rows: Vec<PrRow> = serde_json::from_value(case["input"].clone()).expect("rows parse");
        let expanded: BTreeSet<String> =
            serde_json::from_value(case["expanded"].clone()).expect("expanded parses");
        let ordered = order(&fold_stacks(&rows, &expanded));
        let ui = &case["ui"];
        let silenced: HashSet<String> =
            serde_json::from_value(ui["silenced"].clone()).expect("silenced parses");
        let watch = watch_of(ui);
        let workspaces = workspaces_of(ui);
        let decor = decor_of(ui);
        let message = text(ui, "message").unwrap_or_default();
        let bound = text(ui, "bound").unwrap_or_default();
        let view = ViewState {
            selected: number(ui, "selected"),
            offset: number(ui, "offset"),
            height: number(ui, "height"),
            width: number(ui, "width"),
            message: &message,
            now_ms: ui["now"].as_i64().unwrap_or(0),
            silenced: &silenced,
            watch: watch.as_ref(),
            workspaces: &workspaces,
            bound: &bound,
            decor: decor.as_ref(),
        };
        let sort = match ui["sort"].as_str() {
            Some("age") => SortMode::Age,
            Some("alpha") => SortMode::Alpha,
            _ => SortMode::Status,
        };
        let state = ReviewsState { view, sort };
        let urls: Vec<&str> = ordered.iter().map(|row| row.url.as_str()).collect();

        assert_eq!(json!(urls), case["order"], "{name}: order");
        assert_eq!(
            json!(line_count(&ordered)),
            case["lineCount"],
            "{name}: line count"
        );
        assert_eq!(
            json!(animated(&ordered)),
            case["animated"],
            "{name}: animated"
        );
        assert_eq!(
            json!(scroll(
                &ordered,
                view.selected,
                0,
                view.height.saturating_sub(4).max(1)
            )),
            ui["offset"],
            "{name}: scroll"
        );
        assert_eq!(
            Value::from(render(&ordered, &state)),
            case["lines"],
            "{name}: lines"
        );
    }
}
