//! Reclaimed workspaces, denials and engine errors.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::{last_index, num};
use crate::record::{Denial, EngineError, Reclaim, Record, WsRecords};

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_owned(), value);
}

/// A count as a JSON number.
fn count(total: usize) -> Value {
    num(f64::from(u32::try_from(total).unwrap_or(u32::MAX)))
}

fn strings(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|string| Value::String(string.clone()))
            .collect(),
    )
}

/// ICU root-collation order of the ASCII punctuation, which sorts before digits and letters.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn primary(ch: char) -> (u8, u32) {
    if ch.is_whitespace() {
        (0, u32::from(ch))
    } else if let Some(idx) = PUNCTUATION.find(ch) {
        (1, u32::try_from(idx).unwrap_or(u32::MAX))
    } else if ch.is_ascii_digit() {
        (2, u32::from(ch))
    } else {
        (3, u32::from(ch.to_lowercase().next().unwrap_or(ch)))
    }
}

/// `a.localeCompare(b)` for the ids history keeps (ASCII): punctuation, then digits, then letters ignoring case, a lowercase letter before its capital.
pub(crate) fn locale_cmp(left: &str, second: &str) -> Ordering {
    left.chars()
        .map(primary)
        .cmp(second.chars().map(primary))
        .then_with(|| {
            left.chars()
                .zip(second.chars())
                .find(|(elem, other)| elem != other)
                .map_or(Ordering::Equal, |(elem, other)| {
                    other.is_lowercase().cmp(&elem.is_lowercase())
                })
        })
        .then_with(|| left.cmp(second))
}

/// Reclaim rows as a JSON array.
#[must_use]
pub(crate) fn reclaims(within: &[WsRecords<'_>]) -> Value {
    reclaim_rows(within.iter().map(|weight| {
        let list = weight
            .records
            .iter()
            .filter_map(|rec| {
                if let Record::Reclaim(elem) = rec {
                    Some(&**elem)
                } else {
                    None
                }
            })
            .collect();
        (weight.ws, list)
    }))
}

/// [`reclaims`] over each workspace's reclaims in file order.
#[must_use]
pub(crate) fn reclaim_rows<'a>(lists: impl Iterator<Item = (&'a str, Vec<&'a Reclaim>)>) -> Value {
    let mut rows: Vec<(f64, Value)> = Vec::new();
    for (ws, list) in lists {
        let mut newest: Option<&Reclaim> = None;
        for rec in &list {
            if !newest.is_some_and(|left| rec.at <= left.at) {
                newest = Some(rec);
            }
        }
        let Some(newest) = newest else {
            continue;
        };
        let ended = || {
            list.iter()
                .filter(|rec| rec.action.is_none() || rec.action.as_deref() == Some("kill"))
        };
        let acted = |name: &'static str| {
            list.iter()
                .filter(move |rec| rec.action.as_deref() == Some(name))
        };
        let slept_ms = list.iter().fold(0.0, |total, rec| {
            total
                + match rec.action.as_deref() {
                    Some("resume" | "unpause") => rec.slept_ms.unwrap_or(0.0),
                    _ => 0.0,
                }
        });
        let first = newest.killed.first().map_or("", String::as_str);
        let label = match newest.action.as_deref() {
            Some(left) if !left.is_empty() && left != "kill" => {
                format!("{left} {first}").trim().to_owned()
            }
            _ => first.to_owned(),
        };
        let mut row = Map::new();
        put(&mut row, "ws", Value::String(ws.to_owned()));
        put(&mut row, "count", count(ended().count()));
        put(
            &mut row,
            "cpu",
            count(ended().filter(|rec| rec.reason == "cpu").count()),
        );
        put(
            &mut row,
            "memory",
            count(ended().filter(|rec| rec.reason == "memory").count()),
        );
        put(&mut row, "slept", count(acted("sleep").count()));
        put(&mut row, "reniced", count(acted("deprioritise").count()));
        put(&mut row, "sleptMs", num(slept_ms));
        put(&mut row, "lastAt", num(newest.at));
        put(&mut row, "last", Value::String(label));
        rows.push((newest.at, Value::Object(row)));
    }
    rows.sort_by(|left, second| second.0.total_cmp(&left.0));
    Value::Array(rows.into_iter().map(|(_, val)| val).collect())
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

/// Denial rows as a JSON array.
#[must_use]
pub(crate) fn denials(within: &[WsRecords<'_>]) -> Value {
    denial_rows(within.iter().flat_map(|weight| {
        weight.records.iter().filter_map(move |rec| {
            if let Record::Denial(data) = rec {
                Some((weight.ws, data))
            } else {
                None
            }
        })
    }))
}

/// [`denials`] over every denial, each with its workspace, in workspace order.
#[must_use]
pub(crate) fn denial_rows<'a>(found: impl Iterator<Item = (&'a str, &'a Denial)>) -> Value {
    let mut index: HashMap<(&str, &str), usize> = HashMap::new();
    let mut cases: Vec<Case> = Vec::new();
    for (ws, data) in found {
        let slot = *index
            .entry((data.source.as_str(), data.rule.as_str()))
            .or_insert_with(|| {
                cases.push(Case {
                    source: data.source.clone(),
                    rule: data.rule.clone(),
                    reason: data.reason.clone(),
                    count: 0.0,
                    workspaces: Vec::new(),
                    tools: Vec::new(),
                    classes: Vec::new(),
                    first_at: data.at,
                    last_at: data.at,
                });
                last_index(&cases)
            });
        let Some(ch) = cases.get_mut(slot) else {
            continue;
        };
        if data.at >= ch.last_at {
            ch.reason.clone_from(&data.reason);
        }
        ch.count += 1.0;
        ch.first_at = ch.first_at.min(data.at);
        ch.last_at = ch.last_at.max(data.at);
        if !ch.workspaces.iter().any(|elem| elem == ws) {
            ch.workspaces.push(ws.to_owned());
        }
        if !ch.tools.contains(&data.tool) {
            ch.tools.push(data.tool.clone());
        }
        if let Some(cls) = data.cls.as_ref().filter(|string| !string.is_empty())
            && !ch.classes.contains(cls)
        {
            ch.classes.push(cls.clone());
        }
    }
    for ch in &mut cases {
        ch.workspaces.sort();
        ch.tools.sort();
        ch.classes.sort();
    }
    cases.sort_by(|left, second| {
        second
            .count
            .total_cmp(&left.count)
            .then_with(|| second.last_at.total_cmp(&left.last_at))
            .then_with(|| locale_cmp(&left.rule, &second.rule))
    });
    Value::Array(
        cases
            .iter()
            .map(|ch| {
                let mut row = Map::new();
                put(&mut row, "source", Value::String(ch.source.clone()));
                put(&mut row, "rule", Value::String(ch.rule.clone()));
                put(&mut row, "reason", Value::String(ch.reason.clone()));
                put(&mut row, "count", num(ch.count));
                put(&mut row, "workspaces", strings(&ch.workspaces));
                put(&mut row, "tools", strings(&ch.tools));
                put(&mut row, "commandClasses", strings(&ch.classes));
                put(&mut row, "firstAt", num(ch.first_at));
                put(&mut row, "lastAt", num(ch.last_at));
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
    /// The optional keys, in the order they were first set.
    extras: Vec<(&'static str, Value)>,
}

fn set_extra(extras: &mut Vec<(&'static str, Value)>, key: &'static str, value: Value) {
    match extras.iter_mut().find(|(kind, _)| *kind == key) {
        Some(slot) => slot.1 = value,
        None => extras.push((key, value)),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(second) => *second,
        Value::Number(total) => total.as_f64().is_some_and(|elem| elem != 0.0),
        Value::String(string) => !string.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Error rows as a JSON array.
#[must_use]
pub(crate) fn errors(records: &[Record], since: f64) -> Value {
    let mut ordered: Vec<&EngineError> = records
        .iter()
        .filter_map(|rec| {
            if let Record::EngineError(err) = rec
                && err.at >= since
            {
                Some(&**err)
            } else {
                None
            }
        })
        .collect();
    ordered.sort_by(|left, second| left.at.total_cmp(&second.at));
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut rows: Vec<Fault> = Vec::new();
    for rec in ordered {
        let slot = *index.entry(rec.fp.as_str()).or_insert_with(|| {
            rows.push(Fault {
                fp: rec.fp.clone(),
                component: rec.component.clone(),
                message: rec.message.clone(),
                count: 0.0,
                first_at: rec.at,
                last_at: rec.at,
                workspaces: Vec::new(),
                fatal: false,
                extras: Vec::new(),
            });
            last_index(&rows)
        });
        let Some(row) = rows.get_mut(slot) else {
            continue;
        };
        row.count += rec.count;
        row.last_at = row.last_at.max(rec.at);
        row.first_at = row.first_at.min(rec.at);
        row.message.clone_from(&rec.message);
        if let Some(ws) = rec.ws.as_ref().filter(|string| !string.is_empty())
            && !row.workspaces.contains(ws)
        {
            row.workspaces.push(ws.clone());
            row.workspaces.sort();
        }
        for (key, text) in [
            ("stack", &rec.stack),
            ("frame", &rec.frame),
            ("build", &rec.build),
        ] {
            if let Some(item) = text.as_ref().filter(|string| !string.is_empty()) {
                set_extra(&mut row.extras, key, Value::String(item.clone()));
            }
        }
        if let Some(op) = rec.op.as_ref().filter(|val| truthy(val)) {
            set_extra(&mut row.extras, "op", op.clone());
        }
        if rec.fatal == Some(true) {
            row.fatal = true;
        }
    }
    rows.sort_by(|left, second| {
        second
            .count
            .total_cmp(&left.count)
            .then_with(|| second.last_at.total_cmp(&left.last_at))
            .then_with(|| locale_cmp(&left.fp, &second.fp))
    });
    Value::Array(
        rows.into_iter()
            .map(|file| {
                let mut row = Map::new();
                put(&mut row, "fp", Value::String(file.fp));
                put(&mut row, "component", Value::String(file.component));
                put(&mut row, "message", Value::String(file.message));
                put(&mut row, "count", num(file.count));
                put(&mut row, "firstAt", num(file.first_at));
                put(&mut row, "lastAt", num(file.last_at));
                put(&mut row, "workspaces", strings(&file.workspaces));
                put(&mut row, "fatal", Value::Bool(file.fatal));
                for (key, value) in file.extras {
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
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn view(ws: &str, records: &[Record]) -> Value {
        let list: Vec<&Record> = records.iter().collect();
        reclaims(&[WsRecords { ws, records: list }])
    }

    #[test]
    fn reclaim_actions_count_by_kind_and_the_newest_names_its_action() {
        let rec = recs(&[
            r#"{"kind":"reclaim","at":1,"reason":"cpu","killed":["nx"]}"#,
            r#"{"kind":"reclaim","at":2,"reason":"memory","action":"sleep","killed":["tsc"]}"#,
            r#"{"kind":"reclaim","at":3,"reason":"cpu","action":"deprioritise","killed":[]}"#,
            r#"{"kind":"reclaim","at":4,"reason":"cpu","action":"unpause","sleptMs":500}"#,
            r#"{"kind":"reclaim","at":5,"reason":"cpu","action":"resume","sleptMs":250,"killed":["vite"]}"#,
        ]);
        assert_eq!(
            view("w", &rec),
            json!([{"ws":"w","count":1,"cpu":1,"memory":0,"slept":1,"reniced":1,"sleptMs":750,"lastAt":5,"last":"resume vite"}])
        );
    }

    #[test]
    fn a_workspace_with_no_reclaim_has_no_row() {
        assert_eq!(view("w", &recs(&[r#"{"kind":"audit","at":1}"#])), json!([]));
    }

    #[test]
    fn denials_tie_on_count_and_time_sort_by_rule_with_punctuation_before_digits() {
        let rec = recs(&[
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:b2","reason":"x"}"#,
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:b-a","reason":"y","cls":"git"}"#,
            r#"{"kind":"denial","at":1,"source":"guard","tool":"Bash","rule":"guard:B1","reason":"z"}"#,
        ]);
        let list: Vec<&Record> = rec.iter().collect();
        let got = denials(&[WsRecords {
            ws: "w",
            records: list,
        }]);
        let rules: Vec<&str> = got
            .as_array()
            .unwrap()
            .iter()
            .map(|val| val["rule"].as_str().unwrap())
            .collect();
        assert_eq!(rules, ["guard:b-a", "guard:B1", "guard:b2"]);
    }

    #[test]
    fn a_denial_keeps_the_newest_reason_and_each_tool_once() {
        let rec = recs(&[
            r#"{"kind":"denial","at":5,"source":"user","tool":"Read","rule":"r","reason":"new"}"#,
            r#"{"kind":"denial","at":2,"source":"user","tool":"Bash","rule":"r","reason":"old"}"#,
            r#"{"kind":"denial","at":3,"source":"user","tool":"Bash","rule":"r","reason":"mid","cls":""}"#,
        ]);
        let list: Vec<&Record> = rec.iter().collect();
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
        let rec = recs(&[
            r#"{"kind":"engine-error","at":2,"fp":"a","component":"c","message":"m2","count":2,"ws":"z","build":"b2","stack":"s"}"#,
            r#"{"kind":"engine-error","at":1,"fp":"a","component":"c","message":"m1","count":1,"ws":"y","frame":"f","build":"b1","fatal":false}"#,
            r#"{"kind":"engine-error","at":0,"fp":"old","component":"c","message":"m","count":9}"#,
        ]);
        assert_eq!(
            errors(&rec, 1.0),
            json!([{"fp":"a","component":"c","message":"m2","count":3,"firstAt":1,"lastAt":2,"workspaces":["y","z"],"fatal":false,"frame":"f","build":"b2","stack":"s"}])
        );
    }
}
