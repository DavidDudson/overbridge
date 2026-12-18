//! `working-hours` and the clock times it is made of.

use crate::js::{Obj, def, stringify};
use crate::problems::Problems;
use serde_json::{Value, json};

const WORKING_HOURS_KEYS: &[&str] = &["days", "start", "end", "breaks"];

const BREAK_KEYS: &[&str] = &["start", "end"];

const WEEKDAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// `parseClock`: `H:MM` or `HH:MM` from 00:00 to 24:00, as minutes.
fn parse_clock(text: &str) -> Option<i64> {
    let (handle, msg) = text.trim().split_once(':')?;
    let digits = |state: &str, len: std::ops::RangeInclusive<usize>| {
        len.contains(&state.len()) && state.bytes().all(|second| second.is_ascii_digit())
    };

    if !digits(handle, 1..=2) || !digits(msg, 2..=2) {
        return None;
    }

    let (hours, minutes): (i64, i64) = (handle.parse().ok()?, msg.parse().ok()?);
    let total = hours.saturating_mul(60).saturating_add(minutes);

    (minutes < 60 && total <= 1440).then_some(total)
}

fn clock_field(pred: &mut Problems, obj: &Obj, key: &str, path: &str) -> Option<i64> {
    let Some(val) = def(obj, key) else {
        pred.add(
            &format!("{path}.{key}"),
            "required, a quoted local time such as \"09:00\"",
        );

        return None;
    };
    let minutes = val.as_str().and_then(parse_clock);

    if minutes.is_none() {
        pred.add(&format!("{path}.{key}"), &format!("expected a quoted local time from \"00:00\" to \"24:00\", such as \"09:00\" (got {})", stringify(val)));
    }

    minutes
}

pub(super) fn parse_working_hours(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|result| !result.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "working-hours",
            &format!("expected a mapping with {}", WORKING_HOURS_KEYS.join(", ")),
        );

        return None;
    };
    let path = "working-hours";

    pred.unknown_keys(raw, WORKING_HOURS_KEYS, path);
    let names = pred.string_list(raw, "days", path).unwrap_or_default();
    let days: Vec<&String> = names
        .iter()
        .filter(|data| WEEKDAYS.contains(&data.as_str()))
        .collect();

    for data in names
        .iter()
        .filter(|data| !WEEKDAYS.contains(&data.as_str()))
    {
        pred.add(
            "working-hours.days",
            &format!(
                "expected days from {} (got \"{data}\")",
                WEEKDAYS.join(", ")
            ),
        );
    }

    if def(raw, "days").is_none() || names.is_empty() {
        pred.add(
            "working-hours.days",
            "required, a non-empty list such as [mon, tue, wed, thu, fri]",
        );
    }

    let start = clock_field(pred, raw, "start", path);
    let end = clock_field(pred, raw, "end", path);

    if let (Some(state), Some(err)) = (start, end)
        && state >= err
    {
        pred.add("working-hours.end", "expected a time after start");
    }

    let empty = Value::Array(Vec::new());
    let raw_breaks = raw
        .get("breaks")
        .filter(|second| !second.is_null())
        .unwrap_or(&empty);
    let Value::Array(raw_breaks) = raw_breaks else {
        pred.add(
            "working-hours.breaks",
            "expected a list of { start, end }, such as [{ start: \"12:00\", end: \"13:00\" }]",
        );

        return None;
    };
    let mut breaks = Vec::new();

    for (idx, second) in raw_breaks.iter().enumerate() {
        let at = format!("working-hours.breaks[{idx}]");
        let Value::Object(second) = second else {
            pred.add(
                &at,
                "expected { start, end }, such as { start: \"12:00\", end: \"13:00\" }",
            );

            continue;
        };

        pred.unknown_keys(second, BREAK_KEYS, &at);
        let state = clock_field(pred, second, "start", &at);
        let err = clock_field(pred, second, "end", &at);
        let (Some(state), Some(err)) = (state, err) else {
            continue;
        };

        if state >= err {
            pred.add(&format!("{at}.end"), "expected a time after start");

            continue;
        }

        if let (Some(arg), Some(third)) = (start, end)
            && (state < arg || err > third)
        {
            pred.add(&at, "expected a break inside start and end");
        }

        breaks.push(json!({ "startMin": state, "endMin": err }));
    }

    let (Some(start), Some(end)) = (start, end) else {
        return None;
    };

    if days.is_empty() || start >= end {
        return None;
    }

    let mut unique: Vec<&String> = Vec::new();

    for data in days {
        if !unique.contains(&data) {
            unique.push(data);
        }
    }

    Some(json!({ "days": unique, "startMin": start, "endMin": end, "breaks": breaks }))
}
