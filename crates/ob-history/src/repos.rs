//! Check time by repo (`summarizeRepos`, `src/history.ts`) and the commands view (`commandRows`, `src/history-report.ts`).

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::{last_index, num};
use crate::record::{Check, Record};
use crate::summary::{check_failed, check_gave_up};

/// One group's check runs (`GroupTally`), in the key order `addCheck` writes.
struct Group<'a> {
    key: &'a str,
    count: f64,
    ms: f64,
    failed: f64,
    gave_up: f64,
    queued_ms: f64,
    cls: &'a str,
    max_ms: f64,
    fulls: Vec<&'a str>,
}

/// One repo's check runs (`RepoSummary`).
struct Repo<'a> {
    name: &'a str,
    count: f64,
    ms: f64,
    queued_ms: f64,
    failed: f64,
    gave_up: f64,
    groups: Vec<Group<'a>>,
}

fn add_check<'a>(groups: &mut Vec<Group<'a>>, rec: &'a Check) {
    let key = rec.group.as_deref().unwrap_or(&rec.command);
    let full = rec.full.as_deref().unwrap_or(&rec.command);
    let failed = if check_failed(rec) { 1.0 } else { 0.0 };
    let gave_up = if check_gave_up(rec) { 1.0 } else { 0.0 };
    if let Some(grp) = groups.iter_mut().find(|grp| grp.key == key) {
        grp.count += 1.0;
        grp.ms += rec.run_ms;
        grp.failed += failed;
        grp.gave_up += gave_up;
        grp.queued_ms += rec.queued_ms;
        grp.cls = &rec.cls;
        grp.max_ms = grp.max_ms.max(rec.run_ms);
        grp.fulls.retain(|file| *file != full);
        grp.fulls.insert(0, full);
        grp.fulls.truncate(3);
    } else {
        groups.push(Group {
            key,
            count: 1.0,
            ms: rec.run_ms,
            failed,
            gave_up,
            queued_ms: rec.queued_ms,
            cls: &rec.cls,
            max_ms: 0.0_f64.max(rec.run_ms),
            fulls: vec![full],
        });
    }
}

fn group_json(grp: &Group<'_>) -> Value {
    let mut meta = Map::new();
    meta.insert("count".to_owned(), num(grp.count));
    meta.insert("ms".to_owned(), num(grp.ms));
    meta.insert("failed".to_owned(), num(grp.failed));
    if grp.gave_up > 0.0 {
        meta.insert("gaveUp".to_owned(), num(grp.gave_up));
    }
    meta.insert("queuedMs".to_owned(), num(grp.queued_ms));
    meta.insert("cls".to_owned(), Value::String(grp.cls.to_owned()));
    meta.insert("maxMs".to_owned(), num(grp.max_ms));
    meta.insert(
        "fulls".to_owned(),
        Value::Array(
            grp.fulls
                .iter()
                .map(|file| Value::String((*file).to_owned()))
                .collect(),
        ),
    );
    Value::Object(meta)
}

/// `summarizeRepos(records)` over every workspace's records in the window, as a JSON array.
///
/// Group keys that are canonical array indices (`"12"`) would be listed first by a JavaScript object; this keeps insertion order.
#[must_use]
pub(crate) fn summarize(records: &[&Record]) -> Value {
    let mut checks: Vec<&Check> = records
        .iter()
        .filter_map(|rec| {
            if let Record::Check(ch) = rec {
                Some(ch)
            } else {
                None
            }
        })
        .collect();
    checks.sort_by(|first, second| first.at.total_cmp(&second.at));

    let mut repos: Vec<Repo<'_>> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for rec in checks {
        let slot = index.get(rec.repo.as_str()).copied().unwrap_or_else(|| {
            repos.push(Repo {
                name: &rec.repo,
                count: 0.0,
                ms: 0.0,
                queued_ms: 0.0,
                failed: 0.0,
                gave_up: 0.0,
                groups: Vec::new(),
            });
            let last = last_index(&repos);
            index.insert(&rec.repo, last);
            last
        });
        let Some(item) = repos.get_mut(slot) else {
            continue;
        };
        item.count += 1.0;
        item.ms += rec.run_ms;
        item.queued_ms += rec.queued_ms;
        if check_failed(rec) {
            item.failed += 1.0;
        }
        if check_gave_up(rec) {
            item.gave_up += 1.0;
        }
        add_check(&mut item.groups, rec);
    }

    Value::Array(
        repos
            .iter()
            .map(|item| {
                let mut meta = Map::new();
                meta.insert("repo".to_owned(), Value::String(item.name.to_owned()));
                meta.insert("count".to_owned(), num(item.count));
                meta.insert("ms".to_owned(), num(item.ms));
                meta.insert("queuedMs".to_owned(), num(item.queued_ms));
                meta.insert("failed".to_owned(), num(item.failed));
                if item.gave_up > 0.0 {
                    meta.insert("gaveUp".to_owned(), num(item.gave_up));
                }
                let mut groups = Map::new();
                for grp in &item.groups {
                    groups.insert(grp.key.to_owned(), group_json(grp));
                }
                meta.insert("groups".to_owned(), Value::Object(groups));
                Value::Object(meta)
            })
            .collect(),
    )
}

/// ICU root-collation order of the ASCII punctuation (after whitespace, before digits).
const PUNCT_ORDER: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// A collation key of one character: its primary weight (punctuation, digits, then letters regardless of case).
fn primary(ch: char) -> (u8, u32) {
    if ch == ' ' || ch.is_whitespace() {
        (0, u32::from(ch))
    } else if let Some(point) = PUNCT_ORDER.find(ch) {
        (1, u32::try_from(point).unwrap_or(0))
    } else if ch.is_ascii_digit() {
        (2, u32::from(ch))
    } else {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        (3, u32::from(lower))
    }
}

/// `a.localeCompare(b)` for the command labels: case-insensitive first, then lowercase before uppercase.
/// Exact for ASCII; other characters fall back to their lowercase code point.
pub(crate) fn locale_compare(first: &str, second: &str) -> Ordering {
    first
        .chars()
        .map(primary)
        .cmp(second.chars().map(primary))
        .then_with(|| {
            first
                .chars()
                .zip(second.chars())
                .find(|(elem, other)| elem != other)
                .map_or(Ordering::Equal, |(elem, other)| {
                    // lowercase sorts before uppercase
                    other.is_lowercase().cmp(&elem.is_lowercase())
                })
        })
}

fn field(src: &Value, key: &str) -> Option<Value> {
    src.get(key).filter(|value| !value.is_null()).cloned()
}

fn ms_of(row: &Map<String, Value>) -> f64 {
    row.get("ms").and_then(Value::as_f64).unwrap_or(0.0)
}

fn zero_or(src: &Value, key: &str) -> Value {
    field(src, key).unwrap_or_else(|| num(0.0))
}

fn row(source: &str, label: &str, src: &Value, check: bool) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert("source".to_owned(), Value::String(source.to_owned()));
    meta.insert("label".to_owned(), Value::String(label.to_owned()));
    for key in ["cls", "count", "ms"] {
        if let Some(value) = field(src, key) {
            meta.insert(key.to_owned(), value);
        }
    }
    let max = if check {
        Some(zero_or(src, "maxMs"))
    } else {
        field(src, "maxMs")
    };
    if let Some(value) = max {
        meta.insert("maxMs".to_owned(), value);
    }
    for key in ["failed", "gaveUp"] {
        if let Some(value) = field(src, key) {
            meta.insert(key.to_owned(), value);
        }
    }
    meta.insert(
        "queuedMs".to_owned(),
        if check {
            field(src, "queuedMs").unwrap_or_else(|| num(0.0))
        } else {
            num(0.0)
        },
    );
    meta.insert(
        "fulls".to_owned(),
        if check {
            field(src, "fulls").unwrap_or_else(|| Value::Array(Vec::new()))
        } else {
            Value::Array(Vec::new())
        },
    );
    if check {
        meta.insert("ctx".to_owned(), num(0.0));
        meta.insert("ctxN".to_owned(), num(0.0));
    } else {
        meta.insert("ctx".to_owned(), zero_or(src, "ctx"));
        meta.insert("ctxN".to_owned(), zero_or(src, "ctxN"));
    }
    meta
}

/// `commandRows(dashboard)` from the merged summary's JSON (`Summary::to_json`), as a JSON array.
#[must_use]
pub(crate) fn command_rows(dashboard: &Value) -> Value {
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    for (source, key, check) in [("bash", "commands", false), ("check", "groups", true)] {
        if let Some(Value::Object(entries)) = dashboard.get(key) {
            for (label, src) in entries {
                rows.push(row(source, label, src, check));
            }
        }
    }
    rows.sort_by(|first, second| {
        ms_of(second).total_cmp(&ms_of(first)).then_with(|| {
            let la = first
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let lb = second
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default();
            locale_compare(la, lb)
        })
    });
    Value::Array(rows.into_iter().map(Value::Object).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// How a check ended.
    #[derive(Clone, Copy)]
    enum Ended {
        Exit(f64),
        Killed,
    }

    fn check(at: f64, repo: &str, command: &str, group: Option<&str>, ended: Ended) -> Record {
        let (exit, killed) = match ended {
            Ended::Exit(code) => (code, false),
            Ended::Killed => (1.0, true),
        };
        let value = json!({"kind":"check","at":at,"repo":repo,"command":command,"group":group,"cls":"test",
            "queuedMs":1,"runMs":10,"exit":exit,"killed":killed});
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn killed_runs_do_not_fail_and_fulls_are_newest_first_capped_at_three() {
        let history = [
            check(4.0, "r", "d", Some("g"), Ended::Killed),
            check(1.0, "r", "a", Some("g"), Ended::Exit(1.0)),
            check(2.0, "r", "b", Some("g"), Ended::Exit(0.0)),
            check(3.0, "r", "c", Some("g"), Ended::Exit(0.0)),
            check(5.0, "r", "b", Some("g"), Ended::Exit(0.0)),
        ];
        let refs: Vec<&Record> = history.iter().collect();
        let got = summarize(&refs);
        assert_eq!(got[0]["failed"], json!(1));
        assert_eq!(got[0]["groups"]["g"]["fulls"], json!(["b", "d", "c"]));
        assert_eq!(got[0]["groups"]["g"]["count"], json!(5));
    }

    #[test]
    fn a_run_the_queue_gave_up_on_is_counted_apart_from_failures() {
        let history = [
            check(1.0, "r", "a", Some("g"), Ended::Exit(1.0)),
            check(2.0, "r", "a", Some("g"), Ended::Exit(75.0)),
        ];
        let refs: Vec<&Record> = history.iter().collect();
        let got = summarize(&refs);
        for tally in [&got[0], &got[0]["groups"]["g"]] {
            assert_eq!(tally["failed"], json!(1), "{tally}");
            assert_eq!(tally["gaveUp"], json!(1), "{tally}");
        }
        let rows = command_rows(&json!({"groups": got[0]["groups"]}));
        assert_eq!(rows[0]["gaveUp"], json!(1));
    }

    #[test]
    fn commands_match_the_golden_for_the_golden_dashboard() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/perf/perf.json");
        let want: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for label in ["1h", "24h", "7d", "all"] {
            let weight = &want["windows"][label];
            assert_eq!(
                command_rows(&weight["dashboard"]),
                weight["commands"],
                "{label}"
            );
        }
    }

    #[test]
    fn no_group_falls_back_to_the_command() {
        let history = [check(1.0, "r", "just x", None, Ended::Exit(0.0))];
        let refs: Vec<&Record> = history.iter().collect();
        assert_eq!(
            summarize(&refs)[0]["groups"]["just x"]["cls"],
            json!("test")
        );
    }

    #[test]
    fn rows_sort_by_ms_then_label_and_bash_missing_fields_are_omitted() {
        let dash = json!({
            "commands": {"b": {"cls":"git","count":1,"ms":5}, "A": {"cls":"git","count":1,"ms":5,"maxMs":5,"failed":0}},
            "groups": {"a": {"cls":"test","count":1,"ms":9,"failed":0,"queuedMs":2,"fulls":["x"]}}
        });
        let got = command_rows(&dash);
        let labels: Vec<&str> = got
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|rec| rec["label"].as_str())
            .collect();
        assert_eq!(labels, ["a", "A", "b"]);
        assert_eq!(got[0]["maxMs"], json!(0));
        assert!(got[2].get("maxMs").is_none());
        assert_eq!(got[2]["ctx"], json!(0));
    }
}
