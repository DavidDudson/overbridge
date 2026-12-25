//! The model and the renderers against `tests/golden/turns/model.json` (recorded with `TZ=UTC`).

use ob_termtext::strip_ansi;
use std::collections::BTreeSet;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::model::{
    DiffTarget, Record, RecordKind, RingTurn, Sel, TurnEntry, TurnFile, TurnsKey, TurnsState,
    entries_of, key_of_row, rows_of, step_turns, target_of, top_for,
};
use super::render::{PaneSize, View, categories, turns, wanted_rows};

fn golden() -> Value {
    serde_json::from_str(include_str!("../../tests/golden/turns/model.json")).unwrap_or(Value::Null)
}

fn get<'value>(value: &'value Value, key: &str) -> &'value Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn number(value: &Value, key: &str) -> u64 {
    get(value, key).as_u64().unwrap_or_default()
}

fn text(value: &Value, key: &str) -> String {
    get(value, key).as_str().unwrap_or_default().to_owned()
}

fn list<'value>(value: &'value Value, key: &str) -> &'value [Value] {
    get(value, key).as_array().map_or(&[], Vec::as_slice)
}

fn file_of(value: &Value) -> TurnFile {
    TurnFile {
        repo: text(value, "repo"),
        path: text(value, "path"),
        added: number(value, "added"),
        deleted: number(value, "deleted"),
    }
}

fn ring(golden: &Value) -> Vec<RingTurn> {
    list(golden, "ring")
        .iter()
        .map(|turn| RingTurn {
            at: number(turn, "at"),
            ended_at: get(turn, "endedAt").as_u64(),
            ended: !get(turn, "end").is_null(),
            prompt: get(turn, "prompt").as_str().map(str::to_owned),
            files: list(turn, "files").iter().map(file_of).collect(),
        })
        .collect()
}

fn records(golden: &Value) -> Vec<Record> {
    list(golden, "records")
        .iter()
        .map(|record| {
            let kind = match text(record, "kind").as_str() {
                "claude"
                    if text(record, "event") == "PreToolUse" && !get(record, "tool").is_null() =>
                {
                    RecordKind::Tool {
                        tool: text(record, "tool"),
                        label: get(record, "label").as_str().map(str::to_owned),
                    }
                }
                "check" => RecordKind::Check {
                    failed: get(record, "exit").as_i64() != Some(0)
                        && get(record, "killed").as_bool() != Some(true),
                },
                "usage" => RecordKind::Usage {
                    context: [
                        number(record, "input"),
                        number(record, "cacheCreate"),
                        number(record, "cacheRead"),
                    ]
                    .iter()
                    .sum(),
                    output: number(record, "output"),
                },
                "context" => RecordKind::Context {
                    added: get(record, "added").as_i64(),
                    after: number(record, "end"),
                },
                _ => RecordKind::Other,
            };

            Record {
                at: number(record, "at"),
                kind,
            }
        })
        .collect()
}

/// `HH:MM:SS` in UTC, the zone the golden was recorded in.
fn clock(ms: u64) -> String {
    let seconds = ms / 1000 % 86_400;

    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn entry_json(entry: &TurnEntry) -> Value {
    let mut out = json!({
        "at": entry.at,
        "running": entry.running,
        "prompt": entry.prompt,
        "category": entry.category.name(),
        "labels": entry.labels,
        "durationMs": entry.duration_ms,
        "calls": entry.calls,
        "tools": entry.tools,
        "checks": entry.checks,
        "failedChecks": entry.failed_checks,
        "files": entry.files.iter().map(|file| json!({"repo": file.repo, "path": file.path, "added": file.added, "deleted": file.deleted})).collect::<Vec<_>>(),
        "added": entry.added,
        "deleted": entry.deleted,
        "repos": entry.repos,
    });

    for (key, value) in [
        ("endedAt", entry.ended_at),
        ("tokens", entry.tokens),
        ("output", entry.output),
    ] {
        if let (Some(number), Some(map)) = (value, out.as_object_mut()) {
            map.insert(key.to_owned(), json!(number));
        }
    }

    if let (Some(repo), Some(map)) = (&entry.repo, out.as_object_mut()) {
        map.insert("repo".to_owned(), json!(repo));
    }

    out
}

fn sel_of(value: &Value) -> Option<Sel> {
    (!value.is_null()).then(|| Sel {
        at: number(value, "at"),
        file: get(value, "file").as_str().map(str::to_owned),
    })
}

fn set_of(value: &Value) -> BTreeSet<u64> {
    value.as_array().map_or_else(BTreeSet::new, |items| {
        items.iter().filter_map(Value::as_u64).collect()
    })
}

fn setup() -> (Value, Vec<TurnEntry>) {
    let golden = golden();
    let entries = entries_of(&ring(&golden), &records(&golden), number(&golden, "now"));

    (golden, entries)
}

#[test]
fn entries_match_the_typescript_model() {
    let (golden, entries) = setup();

    assert_eq!(
        entries.iter().map(entry_json).collect::<Vec<_>>(),
        list(&golden, "entries"),
        "entries"
    );
}

#[test]
fn renders_match_the_typescript_panel() {
    let (golden, entries) = setup();
    let cases = list(&golden, "renders");

    assert_eq!(cases.len(), 72, "every recorded render is replayed");

    for case in cases {
        let state = TurnsState {
            sel: sel_of(get(case, "sel")),
            expanded: set_of(get(case, "expanded")),
        };
        let rows = rows_of(&entries, &state.expanded, &clock);
        let size = PaneSize {
            width: usize::try_from(number(case, "width")).unwrap_or(0),
            height: usize::try_from(number(case, "height")).unwrap_or(0),
        };
        let top = usize::try_from(number(case, "top")).unwrap_or(0);
        let note = get(case, "note").as_str();
        let want: Vec<String> = list(case, "lines")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();

        assert_eq!(
            turns(&rows, &state, &View { size, top, note }, &clock),
            want,
            "case {case}"
        );
    }
}

#[test]
fn rows_match_the_typescript_tree() {
    let (golden, entries) = setup();
    let shapes = list(&golden, "rows");
    let expansions = [
        vec![],
        vec![1_797_638_707_000_u64],
        vec![1_797_638_707_000, 1_797_642_507_000],
    ];

    assert_eq!(shapes.len(), expansions.len(), "one tree per expansion");

    for (shape, expanded) in shapes.iter().zip(expansions) {
        let rows = rows_of(&entries, &expanded.into_iter().collect(), &clock);
        let got: Vec<Value> = rows
            .iter()
            .map(|row| match row {
                super::model::Row::Turn { turn, .. } => json!({"kind": "turn", "at": turn.at}),
                super::model::Row::Detail { turn, text } => json!({"kind": "detail", "at": turn.at, "text": text}),
                super::model::Row::File { turn, file } => json!({"kind": "file", "at": turn.at, "file": {"repo": file.repo, "path": file.path, "added": file.added, "deleted": file.deleted}}),
            })
            .collect();

        assert_eq!(
            &got,
            shape.as_array().map_or(&[][..], Vec::as_slice),
            "rows"
        );
    }
}

#[test]
fn steps_and_targets_match() {
    let (golden, entries) = setup();
    let steps = list(&golden, "steps");

    assert_eq!(steps.len(), 56, "every recorded step is replayed");

    for case in steps {
        let state = TurnsState {
            sel: sel_of(get(case, "sel")),
            expanded: set_of(get(case, "expanded")),
        };
        let key = match text(case, "key").as_str() {
            "up" => TurnsKey::Up,
            "down" => TurnsKey::Down,
            "top" => TurnsKey::Top,
            "bottom" => TurnsKey::Bottom,
            "toggle" => TurnsKey::Toggle,
            "expand" => TurnsKey::Expand,
            _ => TurnsKey::Collapse,
        };
        let rows = rows_of(&entries, &state.expanded, &clock);
        let next = step_turns(&state, &rows, key);
        let result = get(case, "result");
        let want_sel = sel_of(get(result, "sel"));

        assert_eq!(next.sel, want_sel, "selection after {case}");
        assert_eq!(
            next.expanded,
            set_of(get(result, "expanded")),
            "expanded after {case}"
        );

        let after = rows_of(&entries, &next.expanded, &clock);
        let target = target_of(&after, next.sel.as_ref(), &entries).map_or(Value::Null, |DiffTarget { at, file }| {
            let mut out = json!({});

            if let (Some(at), Some(map)) = (at, out.as_object_mut()) {
                map.insert("at".to_owned(), json!(at));
            }

            if let (Some(file), Some(map)) = (file, out.as_object_mut()) {
                map.insert("file".to_owned(), json!({"repo": file.repo, "path": file.path, "added": file.added, "deleted": file.deleted}));
            }

            out
        });

        assert_eq!(&target, get(case, "target"), "target after {case}");
        assert_eq!(
            rows.iter().filter_map(key_of_row).count() > 0,
            !rows.is_empty(),
            "keys exist"
        );
    }
}

#[test]
fn categories_scroll_and_height_match() {
    let (golden, entries) = setup();

    for case in list(&golden, "cats") {
        let want: Vec<String> = list(case, "lines")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let width = usize::try_from(number(case, "width")).unwrap_or(0);
        let height = usize::try_from(number(case, "height")).unwrap_or(0);

        assert_eq!(
            categories(&entries, width, height),
            want,
            "categories {width}x{height}"
        );
    }

    for case in list(&golden, "tops") {
        let [sel, top, body, count] = ["sel", "top", "body", "count"]
            .map(|key| usize::try_from(number(&case.clone(), key)).unwrap_or(0));

        assert_eq!(
            top_for(sel, top, body, count),
            usize::try_from(number(case, "result")).unwrap_or(0),
            "top_for {case}"
        );
    }

    for case in list(&golden, "wanted") {
        assert_eq!(
            wanted_rows(usize::try_from(number(case, "n")).unwrap_or(0)),
            usize::try_from(number(case, "result")).unwrap_or(0),
            "wanted {case}"
        );
    }
}

#[test]
fn counts_past_32_bits_keep_their_share() {
    assert_eq!(super::model::compact(4_800_000_000), "4800.0M", "compact");
    assert_eq!(
        super::model::percent(2_400_000_000, 4_800_000_000),
        "50%",
        "percent"
    );
}

#[test]
fn a_turn_shows_the_context_its_stop_records_added() {
    let turn = |at| RingTurn {
        at,
        ended_at: Some(at + 5_000),
        ended: true,
        prompt: Some("fix it".to_owned()),
        files: Vec::new(),
    };
    let context = |at, added| Record {
        at,
        kind: RecordKind::Context {
            added: Some(added),
            after: 0,
        },
    };
    let ring = [turn(0), turn(100_000), turn(200_000), turn(300_000)];
    let records = [
        context(105_000, 12_400),
        context(204_000, -80_000),
        context(305_000, 900),
        context(306_000, 100),
    ];
    let entries = entries_of(&ring, &records, 400_000);
    let rows = rows_of(&entries, &BTreeSet::new(), &clock);
    let view = View {
        size: PaneSize {
            width: 120,
            height: 6,
        },
        top: 0,
        note: None,
    };
    let lines = turns(&rows, &TurnsState::default(), &view, &clock);
    let column = lines[0]
        .split_once("ctx added")
        .map(|(before, _)| before.chars().count());
    // the header's bold code is four characters the plain rows lack
    let start = column.unwrap_or(0).saturating_sub(4);
    let cells: Vec<String> = lines[1..5]
        .iter()
        .map(|line| {
            strip_ansi(line)
                .chars()
                .skip(start)
                .take(9)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .collect();

    // newest first
    assert_eq!(cells, ["+1k", "−80k", "+12k", "—"]);
}

#[test]
fn the_selected_row_drops_the_escape_of_a_cut_sequence() {
    let entries = [RingTurn {
        at: 1_000,
        ended_at: Some(6_000),
        ended: true,
        prompt: Some("red \u{1b}[3\u{2026}".to_owned()),
        files: Vec::new(),
    }];
    let entries = entries_of(&entries, &[], 10_000);
    let expanded = BTreeSet::new();
    let rows = rows_of(&entries, &expanded, &clock);
    let view = View {
        size: PaneSize {
            width: 80,
            height: 10,
        },
        top: 0,
        note: None,
    };

    let lines = turns(&rows, &TurnsState::default(), &view, &clock);
    let selected = strip_ansi(&lines[1]);

    assert!(selected.contains("red [3"), "{selected:?}");
    assert!(!selected.contains('\u{1b}'), "{selected:?}");
}
