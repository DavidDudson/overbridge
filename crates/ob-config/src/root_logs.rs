//! `logs`: the root's log retention block, with its size and age parsers.

use crate::js::{num_json, number_with_unit, to_js_string};
use crate::problems::Problems;
use serde_json::{Value, json};

const LOGS_KEYS: &[&str] = &["level", "max-size", "max-files", "max-total", "max-age"];
const LOG_LEVELS: &[&str] = &["error", "warn", "info", "debug"];
const MB: f64 = 1_048_576.0;
const DAY_MS: f64 = 86_400_000.0;

pub(crate) fn default_logs() -> Value {
    json!({ "level": "info", "maxSize": 5 * 1_048_576, "maxFiles": 5, "maxTotal": 200 * 1_048_576, "maxAge": 14 * 86_400_000_i64 })
}

/** `parseBytes`: `5MB`, `512k`, `1g` or a bare byte count. */
fn parse_bytes(value: &Value) -> Option<f64> {
    let (number, unit) = number_with_unit(&to_js_string(value))?;
    let factor = match unit.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => MB,
        "g" | "gb" => 1024.0 * MB,
        _ => return None,
    };
    let bytes = (number * factor).floor();

    (bytes > 0.0).then_some(bytes)
}

fn parse_age(value: &Value) -> Option<f64> {
    let (number, unit) = number_with_unit(&to_js_string(value))?;
    let ms = number
        * match unit.as_str() {
            "" | "d" => DAY_MS,
            "h" => 3_600_000.0,
            "m" => 60_000.0,
            _ => return None,
        };

    (ms > 0.0).then_some(ms)
}

fn parse_count(value: &Value) -> Option<f64> {
    let text = to_js_string(value);
    let text = text.trim();
    let number: f64 = if !text.is_empty() && text.bytes().all(|second| second.is_ascii_digit()) {
        text.parse().ok()?
    } else {
        0.0
    };

    (number >= 1.0).then_some(number)
}

type SizeParser = fn(&Value) -> Option<f64>;

fn set_field(out: &mut Value, key: &str, value: Value) {
    if let Some(map) = out.as_object_mut() {
        map.insert(key.into(), value);
    }
}

pub(crate) fn parse_logs(pred: &mut Problems, raw: Option<&Value>) -> Value {
    let mut out = default_logs();
    let Some(raw) = raw.filter(|result| !result.is_null()) else {
        return out;
    };
    let Value::Object(raw) = raw else {
        pred.add(
            "logs",
            &format!("expected a mapping with {}", LOGS_KEYS.join(", ")),
        );

        return out;
    };

    pred.unknown_keys(raw, LOGS_KEYS, "logs");

    if let Some(level) = raw.get("level") {
        match level.as_str().filter(|line| LOG_LEVELS.contains(line)) {
            Some(line) => set_field(&mut out, "level", line.into()),
            None => pred.add(
                "logs.level",
                &format!("expected one of {}", LOG_LEVELS.join(", ")),
            ),
        }
    }

    let sizes: [(&str, &str, SizeParser, &str); 4] = [
        ("max-size", "maxSize", parse_bytes, "a size such as 5MB"),
        ("max-total", "maxTotal", parse_bytes, "a size such as 200MB"),
        ("max-age", "maxAge", parse_age, "an age such as 14d"),
        (
            "max-files",
            "maxFiles",
            parse_count,
            "a whole number of files, at least 1",
        ),
    ];

    for (key, field, parse, hint) in sizes {
        let Some(val) = raw.get(key) else { continue };

        match parse(val) {
            Some(number) => set_field(&mut out, field, num_json(number)),
            None => pred.add(&format!("logs.{key}"), &format!("expected {hint}")),
        }
    }

    out
}
