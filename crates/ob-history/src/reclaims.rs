//! Reclaimed workspaces, denials and engine errors (`src/reclaim-stats.ts`, `src/denial.ts`, `src/engine-error-stats.ts`).

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::num;
use crate::record::{EngineError, Reclaim, Record, WsRecords};

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_owned(), value);
}

/// A count as a JSON number.
fn count(n: usize) -> Value {
    num(f64::from(u32::try_from(n).unwrap_or(u32::MAX)))
}

fn strings(items: &[String]) -> Value {
    Value::Array(items.iter().map(|s| Value::String(s.clone())).collect())
}

/// ICU root-collation order of the ASCII punctuation, which sorts before digits and letters.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn primary(c: char) -> (u8, u32) {
    if c.is_whitespace() {
        (0, u32::from(c))
    } else if let Some(i) = PUNCTUATION.find(c) {
        (1, u32::try_from(i).unwrap_or(u32::MAX))
    } else if c.is_ascii_digit() {
        (2, u32::from(c))
    } else {
        (3, u32::from(c.to_lowercase().next().unwrap_or(c)))
    }
}

/// `a.localeCompare(b)` for the ids history keeps (ASCII): punctuation, then digits, then letters ignoring case, a lowercase letter before its capital.
pub(crate) fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(primary)
        .cmp(b.chars().map(primary))
        .then_with(|| {
            a.chars()
                .zip(b.chars())
                .find(|(x, y)| x != y)
                .map_or(Ordering::Equal, |(x, y)| {
                    y.is_lowercase().cmp(&x.is_lowercase())
                })
        })
        .then_with(|| a.cmp(b))
}

/// `reclaimRows(within)` as a JSON array.
#[must_use]
pub fn reclaims(within: &[WsRecords<'_>]) -> Value {
    let mut rows: Vec<(f64, Value)> = Vec::new();
    for w in within {
        let list: Vec<&Reclaim> = w
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Reclaim(x) => Some(x),
                _ => None,
            })
            .collect();
        let mut newest: Option<&Reclaim> = None;
        for r in &list {
            if !newest.is_some_and(|a| r.at <= a.at) {
                newest = Some(r);
            }
        }
        let Some(newest) = newest else {
            continue;
        };
        let ended = || {
            list.iter()
                .filter(|r| r.action.is_none() || r.action.as_deref() == Some("kill"))
        };
        let acted = |name: &'static str| {
            list.iter()
                .filter(move |r| r.action.as_deref() == Some(name))
        };
        let slept_ms = list.iter().fold(0.0, |n, r| {
            n + match r.action.as_deref() {
                Some("resume" | "unpause") => r.slept_ms.unwrap_or(0.0),
                _ => 0.0,
            }
        });
        let first = newest.killed.first().map_or("", String::as_str);
        let label = match newest.action.as_deref() {
            Some(a) if !a.is_empty() && a != "kill" => format!("{a} {first}").trim().to_owned(),
            _ => first.to_owned(),
        };
        let mut row = Map::new();
        put(&mut row, "ws", Value::String(w.ws.to_owned()));
        put(&mut row, "count", count(ended().count()));
        put(
            &mut row,
            "cpu",
            count(ended().filter(|r| r.reason == "cpu").count()),
        );
        put(
            &mut row,
            "memory",
            count(ended().filter(|r| r.reason == "memory").count()),
        );
        put(&mut row, "slept", count(acted("sleep").count()));
        put(&mut row, "reniced", count(acted("deprioritise").count()));
        put(&mut row, "sleptMs", num(slept_ms));
        put(&mut row, "lastAt", num(newest.at));
        put(&mut row, "last", Value::String(label));
        rows.push((newest.at, Value::Object(row)));
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    Value::Array(rows.into_iter().map(|(_, v)| v).collect())
}

struct Case {
    source: String,
    rule: String,
    reason: String,
    count: f64,
    workspaces: Vec<String>,
    tools: Vec<String>,
    classes: Vec<String>,
    first_at: f64,
    last_at: f64,
}

/// `denialRows(within)` as a JSON array.
#[must_use]
pub fn denials(within: &[WsRecords<'_>]) -> Value {
    let mut index: HashMap<(&str, &str), usize> = HashMap::new();
    let mut cases: Vec<Case> = Vec::new();
    for w in within {
        for r in &w.records {
            let Record::Denial(d) = r else {
                continue;
            };
            let slot = *index
                .entry((d.source.as_str(), d.rule.as_str()))
                .or_insert_with(|| {
                    cases.push(Case {
                        source: d.source.clone(),
                        rule: d.rule.clone(),
                        reason: d.reason.clone(),
                        count: 0.0,
                        workspaces: Vec::new(),
                        tools: Vec::new(),
                        classes: Vec::new(),
                        first_at: d.at,
                        last_at: d.at,
                    });
                    cases.len() - 1
                });
            let Some(c) = cases.get_mut(slot) else {
                continue;
            };
            if d.at >= c.last_at {
                c.reason.clone_from(&d.reason);
            }
            c.count += 1.0;
            c.first_at = c.first_at.min(d.at);
            c.last_at = c.last_at.max(d.at);
            if !c.workspaces.iter().any(|x| x == w.ws) {
                c.workspaces.push(w.ws.to_owned());
            }
            if !c.tools.contains(&d.tool) {
                c.tools.push(d.tool.clone());
            }
            if let Some(cls) = d.cls.as_ref().filter(|s| !s.is_empty())
                && !c.classes.contains(cls)
            {
                c.classes.push(cls.clone());
            }
        }
    }
    for c in &mut cases {
        c.workspaces.sort();
        c.tools.sort();
        c.classes.sort();
    }
    cases.sort_by(|a, b| {
        b.count
            .total_cmp(&a.count)
            .then_with(|| b.last_at.total_cmp(&a.last_at))
            .then_with(|| locale_cmp(&a.rule, &b.rule))
    });
    Value::Array(
        cases
            .iter()
            .map(|c| {
                let mut row = Map::new();
                put(&mut row, "source", Value::String(c.source.clone()));
                put(&mut row, "rule", Value::String(c.rule.clone()));
                put(&mut row, "reason", Value::String(c.reason.clone()));
                put(&mut row, "count", num(c.count));
                put(&mut row, "workspaces", strings(&c.workspaces));
                put(&mut row, "tools", strings(&c.tools));
                put(&mut row, "commandClasses", strings(&c.classes));
                put(&mut row, "firstAt", num(c.first_at));
                put(&mut row, "lastAt", num(c.last_at));
                Value::Object(row)
            })
            .collect(),
    )
}

struct Fault {
    fp: String,
    component: String,
    message: String,
    count: f64,
    first_at: f64,
    last_at: f64,
    workspaces: Vec<String>,
    fatal: bool,
    /// The optional keys in the order they were first set, as a JS object gains them.
    extras: Vec<(&'static str, Value)>,
}

fn set_extra(extras: &mut Vec<(&'static str, Value)>, key: &'static str, value: Value) {
    match extras.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => extras.push((key, value)),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `errorRows(engineErrors, since)` as a JSON array.
#[must_use]
pub fn errors(records: &[Record], since: f64) -> Value {
    let mut ordered: Vec<&EngineError> = records
        .iter()
        .filter_map(|r| match r {
            Record::EngineError(e) if e.at >= since => Some(e),
            _ => None,
        })
        .collect();
    ordered.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut rows: Vec<Fault> = Vec::new();
    for r in ordered {
        let slot = *index.entry(r.fp.as_str()).or_insert_with(|| {
            rows.push(Fault {
                fp: r.fp.clone(),
                component: r.component.clone(),
                message: r.message.clone(),
                count: 0.0,
                first_at: r.at,
                last_at: r.at,
                workspaces: Vec::new(),
                fatal: false,
                extras: Vec::new(),
            });
            rows.len() - 1
        });
        let Some(row) = rows.get_mut(slot) else {
            continue;
        };
        row.count += r.count;
        row.last_at = row.last_at.max(r.at);
        row.first_at = row.first_at.min(r.at);
        row.message.clone_from(&r.message);
        if let Some(ws) = r.ws.as_ref().filter(|s| !s.is_empty())
            && !row.workspaces.contains(ws)
        {
            row.workspaces.push(ws.clone());
            row.workspaces.sort();
        }
        for (key, text) in [
            ("stack", &r.stack),
            ("frame", &r.frame),
            ("build", &r.build),
        ] {
            if let Some(t) = text.as_ref().filter(|s| !s.is_empty()) {
                set_extra(&mut row.extras, key, Value::String(t.clone()));
            }
        }
        if let Some(op) = r.op.as_ref().filter(|v| truthy(v)) {
            set_extra(&mut row.extras, "op", op.clone());
        }
        if r.fatal == Some(true) {
            row.fatal = true;
        }
    }
    rows.sort_by(|a, b| {
        b.count
            .total_cmp(&a.count)
            .then_with(|| b.last_at.total_cmp(&a.last_at))
            .then_with(|| locale_cmp(&a.fp, &b.fp))
    });
    Value::Array(
        rows.into_iter()
            .map(|f| {
                let mut row = Map::new();
                put(&mut row, "fp", Value::String(f.fp));
                put(&mut row, "component", Value::String(f.component));
                put(&mut row, "message", Value::String(f.message));
                put(&mut row, "count", num(f.count));
                put(&mut row, "firstAt", num(f.first_at));
                put(&mut row, "lastAt", num(f.last_at));
                put(&mut row, "workspaces", strings(&f.workspaces));
                put(&mut row, "fatal", Value::Bool(f.fatal));
                for (key, value) in f.extras {
                    put(&mut row, key, value);
                }
                Value::Object(row)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn recs(lines: &[&str]) -> Vec<Record> {
        lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn view(ws: &str, records: &[Record]) -> Value {
        let list: Vec<&Record> = records.iter().collect();
        reclaims(&[WsRecords { ws, records: list }])
    }

    #[test]
    fn reclaim_actions_count_by_kind_and_the_newest_names_its_action() {
        let r = recs(&[
            r#"{"kind":"reclaim","at":1,"reason":"cpu","killed":["nx"]}"#,
            r#"{"kind":"reclaim","at":2,"reason":"memory","action":"sleep","killed":["tsc"]}"#,
            r#"{"kind":"reclaim","at":3,"reason":"cpu","action":"deprioritise","killed":[]}"#,
            r#"{"kind":"reclaim","at":4,"reason":"cpu","action":"unpause","sleptMs":500}"#,
            r#"{"kind":"reclaim","at":5,"reason":"cpu","action":"resume","sleptMs":250,"killed":["vite"]}"#,
        ]);
        assert_eq!(
            view("w", &r),
            json!([{"ws":"w","count":1,"cpu":1,"memory":0,"slept":1,"reniced":1,"sleptMs":750,"lastAt":5,"last":"resume vite"}])
        );
    }

    #[test]
    fn a_workspace_with_no_reclaim_has_no_row() {
        assert_eq!(view("w", &recs(&[r#"{"kind":"audit","at":1}"#])), json!([]));
    }

    #[test]
    fn denials_tie_on_count_and_time_sort_by_rule_with_punctuation_before_digits() {
        let r = recs(&[
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:b2","reason":"x"}"#,
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:b-a","reason":"y","cls":"git"}"#,
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:B1","reason":"z"}"#,
        ]);
        let list: Vec<&Record> = r.iter().collect();
        let got = denials(&[WsRecords {
            ws: "w",
            records: list,
        }]);
        let rules: Vec<&str> = got
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["rule"].as_str().unwrap())
            .collect();
        assert_eq!(rules, ["guard:b-a", "guard:B1", "guard:b2"]);
    }

    #[test]
    fn a_denial_keeps_the_newest_reason_and_each_tool_once() {
        let r = recs(&[
            r#"{"kind":"denial","at":5,"source":"user","tool":"Read","rule":"r","reason":"new"}"#,
            r#"{"kind":"denial","at":2,"source":"user","tool":"Bash","rule":"r","reason":"old"}"#,
            r#"{"kind":"denial","at":3,"source":"user","tool":"Bash","rule":"r","reason":"mid","cls":""}"#,
        ]);
        let list: Vec<&Record> = r.iter().collect();
        let got = denials(&[WsRecords {
            ws: "w",
            records: list,
        }]);
        assert_eq!(
            got,
            json!([{"source":"user","rule":"r","reason":"new","count":3,"workspaces":["w"],"tools":["Bash","Read"],"commandClasses":[],"firstAt":2,"lastAt":5}])
        );
    }

    #[test]
    fn errors_gain_optional_keys_in_the_order_first_set_and_take_the_newest_values() {
        let r = recs(&[
            r#"{"kind":"engine-error","at":2,"fp":"a","component":"c","message":"m2","count":2,"ws":"z","build":"b2","stack":"s"}"#,
            r#"{"kind":"engine-error","at":1,"fp":"a","component":"c","message":"m1","count":1,"ws":"y","frame":"f","build":"b1","fatal":false}"#,
            r#"{"kind":"engine-error","at":0,"fp":"old","component":"c","message":"m","count":9}"#,
        ]);
        assert_eq!(
            errors(&r, 1.0),
            json!([{"fp":"a","component":"c","message":"m2","count":3,"firstAt":1,"lastAt":2,"workspaces":["y","z"],"fatal":false,"frame":"f","build":"b2","stack":"s"}])
        );
    }
}
