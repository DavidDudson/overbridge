//! Check time by repo (`summarizeRepos`, `src/history.ts`) and the commands view (`commandRows`, `src/history-report.ts`).

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::record::{Check, Record};

/// One group's check runs (`GroupTally`), in the key order `addCheck` writes.
struct Group<'a> {
    key: &'a str,
    count: f64,
    ms: f64,
    failed: f64,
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
    groups: Vec<Group<'a>>,
}

/// A run that ended non-zero on its own; a killed run is not the command's failure.
fn check_failed(r: &Check) -> bool {
    r.exit != 0.0 && r.killed != Some(true)
}

fn add_check<'a>(groups: &mut Vec<Group<'a>>, r: &'a Check) {
    let key = r.group.as_deref().unwrap_or(&r.command);
    let full = r.full.as_deref().unwrap_or(&r.command);
    let failed = if check_failed(r) { 1.0 } else { 0.0 };
    if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
        g.count += 1.0;
        g.ms += r.run_ms;
        g.failed += failed;
        g.queued_ms += r.queued_ms;
        g.cls = &r.cls;
        g.max_ms = g.max_ms.max(r.run_ms);
        g.fulls.retain(|f| *f != full);
        g.fulls.insert(0, full);
        g.fulls.truncate(3);
    } else {
        groups.push(Group {
            key,
            count: 1.0,
            ms: r.run_ms,
            failed,
            queued_ms: r.queued_ms,
            cls: &r.cls,
            max_ms: 0.0_f64.max(r.run_ms),
            fulls: vec![full],
        });
    }
}

fn group_json(g: &Group<'_>) -> Value {
    let mut m = Map::new();
    m.insert("count".to_owned(), num(g.count));
    m.insert("ms".to_owned(), num(g.ms));
    m.insert("failed".to_owned(), num(g.failed));
    m.insert("queuedMs".to_owned(), num(g.queued_ms));
    m.insert("cls".to_owned(), Value::String(g.cls.to_owned()));
    m.insert("maxMs".to_owned(), num(g.max_ms));
    m.insert(
        "fulls".to_owned(),
        Value::Array(
            g.fulls
                .iter()
                .map(|f| Value::String((*f).to_owned()))
                .collect(),
        ),
    );
    Value::Object(m)
}

/// `summarizeRepos(records)` over every workspace's records in the window, as a JSON array.
///
/// Group keys that are canonical array indices (`"12"`) would be listed first by a JavaScript object; this keeps insertion order.
#[must_use]
pub fn summarize(records: &[&Record]) -> Value {
    let mut checks: Vec<&Check> = records
        .iter()
        .filter_map(|r| match r {
            Record::Check(c) => Some(c),
            _ => None,
        })
        .collect();
    checks.sort_by(|a, b| a.at.total_cmp(&b.at));

    let mut repos: Vec<Repo<'_>> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for r in checks {
        let slot = if let Some(i) = index.get(r.repo.as_str()) {
            *i
        } else {
            repos.push(Repo {
                name: &r.repo,
                count: 0.0,
                ms: 0.0,
                queued_ms: 0.0,
                failed: 0.0,
                groups: Vec::new(),
            });
            index.insert(&r.repo, repos.len() - 1);
            repos.len() - 1
        };
        let Some(t) = repos.get_mut(slot) else {
            continue;
        };
        t.count += 1.0;
        t.ms += r.run_ms;
        t.queued_ms += r.queued_ms;
        if check_failed(r) {
            t.failed += 1.0;
        }
        add_check(&mut t.groups, r);
    }

    Value::Array(
        repos
            .iter()
            .map(|t| {
                let mut m = Map::new();
                m.insert("repo".to_owned(), Value::String(t.name.to_owned()));
                m.insert("count".to_owned(), num(t.count));
                m.insert("ms".to_owned(), num(t.ms));
                m.insert("queuedMs".to_owned(), num(t.queued_ms));
                m.insert("failed".to_owned(), num(t.failed));
                let mut groups = Map::new();
                for g in &t.groups {
                    groups.insert(g.key.to_owned(), group_json(g));
                }
                m.insert("groups".to_owned(), Value::Object(groups));
                Value::Object(m)
            })
            .collect(),
    )
}

/// ICU root-collation order of the ASCII punctuation (after whitespace, before digits).
const PUNCT_ORDER: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// A collation key of one character: its primary weight (punctuation, digits, then letters regardless of case).
fn primary(c: char) -> (u8, u32) {
    if c == ' ' || c.is_whitespace() {
        (0, u32::from(c))
    } else if let Some(p) = PUNCT_ORDER.find(c) {
        (1, u32::try_from(p).unwrap_or(0))
    } else if c.is_ascii_digit() {
        (2, u32::from(c))
    } else {
        let lower = c.to_lowercase().next().unwrap_or(c);
        (3, u32::from(lower))
    }
}

/// `a.localeCompare(b)` for the command labels: case-insensitive first, then lowercase before uppercase.
/// Exact for ASCII; other characters fall back to their lowercase code point.
pub(crate) fn locale_compare(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(primary)
        .cmp(b.chars().map(primary))
        .then_with(|| {
            a.chars()
                .zip(b.chars())
                .find(|(x, y)| x != y)
                .map_or(Ordering::Equal, |(x, y)| {
                    // lowercase sorts before uppercase
                    y.is_lowercase().cmp(&x.is_lowercase())
                })
        })
}

fn field(src: &Value, key: &str) -> Option<Value> {
    src.get(key).filter(|v| !v.is_null()).cloned()
}

fn ms_of(row: &Map<String, Value>) -> f64 {
    row.get("ms").and_then(Value::as_f64).unwrap_or(0.0)
}

fn zero_or(src: &Value, key: &str) -> Value {
    field(src, key).unwrap_or_else(|| num(0.0))
}

fn row(source: &str, label: &str, src: &Value, check: bool) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("source".to_owned(), Value::String(source.to_owned()));
    m.insert("label".to_owned(), Value::String(label.to_owned()));
    for key in ["cls", "count", "ms"] {
        if let Some(v) = field(src, key) {
            m.insert(key.to_owned(), v);
        }
    }
    let max = if check {
        Some(zero_or(src, "maxMs"))
    } else {
        field(src, "maxMs")
    };
    if let Some(v) = max {
        m.insert("maxMs".to_owned(), v);
    }
    if let Some(v) = field(src, "failed") {
        m.insert("failed".to_owned(), v);
    }
    m.insert(
        "queuedMs".to_owned(),
        if check {
            field(src, "queuedMs").unwrap_or_else(|| num(0.0))
        } else {
            num(0.0)
        },
    );
    m.insert(
        "fulls".to_owned(),
        if check {
            field(src, "fulls").unwrap_or_else(|| Value::Array(Vec::new()))
        } else {
            Value::Array(Vec::new())
        },
    );
    if check {
        m.insert("ctx".to_owned(), num(0.0));
        m.insert("ctxN".to_owned(), num(0.0));
    } else {
        m.insert("ctx".to_owned(), zero_or(src, "ctx"));
        m.insert("ctxN".to_owned(), zero_or(src, "ctxN"));
    }
    m
}

/// `commandRows(dashboard)` from the merged summary's JSON (`Summary::to_json`), as a JSON array.
#[must_use]
pub fn command_rows(dashboard: &Value) -> Value {
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    for (source, key, check) in [("bash", "commands", false), ("check", "groups", true)] {
        if let Some(Value::Object(entries)) = dashboard.get(key) {
            for (label, src) in entries {
                rows.push(row(source, label, src, check));
            }
        }
    }
    rows.sort_by(|a, b| {
        ms_of(b).total_cmp(&ms_of(a)).then_with(|| {
            let la = a.get("label").and_then(Value::as_str).unwrap_or_default();
            let lb = b.get("label").and_then(Value::as_str).unwrap_or_default();
            locale_compare(la, lb)
        })
    });
    Value::Array(rows.into_iter().map(Value::Object).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(
        at: f64,
        repo: &str,
        command: &str,
        group: Option<&str>,
        exit: f64,
        killed: bool,
    ) -> Record {
        let v = json!({"kind":"check","at":at,"repo":repo,"command":command,"group":group,"cls":"test",
            "queuedMs":1,"runMs":10,"exit":exit,"killed":killed});
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn killed_runs_do_not_fail_and_fulls_are_newest_first_capped_at_three() {
        let history = [
            check(4.0, "r", "d", Some("g"), 1.0, true),
            check(1.0, "r", "a", Some("g"), 1.0, false),
            check(2.0, "r", "b", Some("g"), 0.0, false),
            check(3.0, "r", "c", Some("g"), 0.0, false),
            check(5.0, "r", "b", Some("g"), 0.0, false),
        ];
        let refs: Vec<&Record> = history.iter().collect();
        let got = summarize(&refs);
        assert_eq!(got[0]["failed"], json!(1));
        assert_eq!(got[0]["groups"]["g"]["fulls"], json!(["b", "d", "c"]));
        assert_eq!(got[0]["groups"]["g"]["count"], json!(5));
    }

    #[test]
    fn commands_match_the_golden_for_the_golden_dashboard() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/perf/perf.json");
        let want: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for label in ["1h", "24h", "7d", "all"] {
            let w = &want["windows"][label];
            assert_eq!(command_rows(&w["dashboard"]), w["commands"], "{label}");
        }
    }

    #[test]
    fn no_group_falls_back_to_the_command() {
        let history = [check(1.0, "r", "just x", None, 0.0, false)];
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
            .filter_map(|r| r["label"].as_str())
            .collect();
        assert_eq!(labels, ["a", "A", "b"]);
        assert_eq!(got[0]["maxMs"], json!(0));
        assert!(got[2].get("maxMs").is_none());
        assert_eq!(got[2]["ctx"], json!(0));
    }
}
