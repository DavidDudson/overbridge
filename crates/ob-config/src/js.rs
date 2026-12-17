//! JavaScript semantics the TypeScript validator relies on: number formatting, key order, string coercion.

#![allow(
    clippy::indexing_slicing,
    reason = "these values are objects this module built or just matched, so a key it indexes exists"
)]

use serde_json::{Map, Number, Value};

/// A parsed config value: what `Json` is in `src/util.ts`.
pub type Json = Value;
pub(crate) type Obj = Map<String, Value>;

/// `Number.MAX_SAFE_INTEGER`.
pub(crate) const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// Why a YAML text was not turned into a value.
pub(crate) enum YamlFault {
    /// The text is not YAML.
    Invalid(String),
    /// The text uses a scalar the two YAML readers resolve differently, so native code leaves it to TypeScript.
    Quirk(&'static str),
}

/// A non-finite float (`.inf`, `.nan`) is a number in Bun's YAML reader, and JSON has no such number, so native
/// code leaves it to TypeScript.
fn yaml_quirk(text: &str) -> Option<&'static str> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| {
            line.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '[' | ']' | '{' | '}'))
        })
        .any(|token| {
            matches!(
                token
                    .trim_start_matches(['+', '-'])
                    .to_ascii_lowercase()
                    .as_str(),
                ".inf" | ".nan"
            )
        })
        .then_some("YAML: a non-finite number")
}

pub(crate) fn parse_yaml(text: &str) -> Result<Json, YamlFault> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }

    if let Some(why) = yaml_quirk(text) {
        return Err(YamlFault::Quirk(why));
    }

    // Bun reads YAML 1.2's core schema: only true/false are booleans, a repeated key keeps its last value, and 1_000 is a string.
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::options::DuplicateKeyPolicy::LastWins,
        strict_booleans: true,
        allow_numeric_underscores: false,
    };

    serde_saphyr::from_str_with_options::<Value>(text, options)
        .map(normalize)
        .map_err(|err| {
            let message = err.to_string();

            if message.contains("multiple YAML documents") {
                YamlFault::Quirk("YAML: several documents")
            } else {
                YamlFault::Invalid(message)
            }
        })
}

/// JS has one number type: a float with no fraction is the integer.
pub(crate) fn normalize(value: Value) -> Value {
    match value {
        Value::Number(num) => match num.as_f64() {
            Some(file) if num.is_f64() && is_int(file) && file.abs() < MAX_SAFE => {
                Value::from(ob_fs::i64_from_f64(file))
            }
            _ => Value::Number(num),
        },
        Value::Array(items) => Value::Array(items.into_iter().map(normalize).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(name, val)| (name, normalize(val)))
                .collect(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    }
}

pub(crate) fn is_int(file: f64) -> bool {
    file.is_finite() && file.fract() == 0.0
}

/// A JSON number the way JS holds it.
pub(crate) fn num_json(file: f64) -> Value {
    if is_int(file) && file.abs() < MAX_SAFE {
        Value::from(ob_fs::i64_from_f64(file))
    } else {
        Number::from_f64(file).map_or(Value::Null, Value::Number)
    }
}

/// `String(number)`.
pub(crate) fn fmt_num(file: f64) -> String {
    if is_int(file) && file.abs() < 1e21 {
        format!("{file:.0}")
    } else {
        file.to_string()
    }
}

/// `JSON.stringify(value)`.
pub(crate) fn stringify(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(right) => right.to_string(),
        Value::Number(num) => num.as_f64().map_or_else(|| num.to_string(), fmt_num),
        Value::String(string) => quote(string),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(stringify).collect::<Vec<_>>().join(",")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            js_keys(map)
                .into_iter()
                .map(|name| format!("{}:{}", quote(name), stringify(&map[name.as_str()])))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn quote(string: &str) -> String {
    serde_json::to_string(string).unwrap_or_else(|_| format!("\"{string}\""))
}

/// `String(value)`.
pub(crate) fn to_js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(right) => right.to_string(),
        Value::Number(num) => num.as_f64().map_or_else(|| num.to_string(), fmt_num),
        Value::String(string) => string.clone(),
        Value::Array(items) => items
            .iter()
            .map(|val| {
                if val.is_null() {
                    String::new()
                } else {
                    to_js_string(val)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// A canonical array index: JS lists these first, ascending, in `Object.keys`.
fn array_index(key: &str) -> Option<u64> {
    let canonical = key == "0"
        || (!key.starts_with('0')
            && !key.is_empty()
            && key.bytes().all(|right| right.is_ascii_digit()));

    canonical
        .then(|| key.parse::<u64>().ok())
        .flatten()
        .filter(|num| *num < u64::from(u32::MAX))
}

/// `Object.keys(obj)`.
pub(crate) fn js_keys(map: &Obj) -> Vec<&String> {
    let mut indexed: Vec<(u64, &String)> = map
        .keys()
        .filter_map(|name| array_index(name).map(|idx| (idx, name)))
        .collect();
    indexed.sort_by_key(|(idx, _)| *idx);
    let rest = map.keys().filter(|name| array_index(name).is_none());

    indexed
        .into_iter()
        .map(|(_, name)| name)
        .chain(rest)
        .collect()
}

/// A value that is present and not null.
pub(crate) fn def<'a>(obj: &'a Obj, key: &str) -> Option<&'a Value> {
    obj.get(key).filter(|val| !val.is_null())
}

/// `typeof v === "number"` and an integer.
pub(crate) fn whole(value: &Value) -> Option<f64> {
    value.as_f64().filter(|file| is_int(*file))
}

/// `x-<name>` keys are left for extensions.
pub(crate) fn is_extension_key(key: &str) -> bool {
    key.strip_prefix("x-")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
}

fn distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();

    for (idx, left_ch) in left.chars().enumerate() {
        let mut prev = row[0];
        let mut before = idx.saturating_add(1);
        row[0] = before;

        for (right_ch, cell) in right.iter().zip(row.iter_mut().skip(1)) {
            let above = *cell;
            *cell = above
                .saturating_add(1)
                .min(before.saturating_add(1))
                .min(prev.saturating_add(usize::from(left_ch != *right_ch)));
            prev = above;
            before = *cell;
        }
    }

    row[right.len()]
}

/// The allowed key closest to `key`, if it is plausibly a typo of it.
pub(crate) fn suggest<'a>(key: &str, allowed: &[&'a str]) -> Option<&'a str> {
    let lower = key.to_lowercase();
    let mut best: Option<&str> = None;
    let mut best_distance = usize::MAX;

    for candidate in allowed {
        let dir = distance(&lower, candidate);

        if dir < best_distance {
            best = Some(candidate);
            best_distance = dir;
        }
    }

    let limit = 2.max(key.encode_utf16().count() / 3);

    if best_distance <= limit { best } else { None }
}

/// Syntax the `regex` crate accepts but a JS `RegExp` rejects or reads differently: native code cannot judge it.
const RUST_ONLY: [&str; 15] = [
    "(?P", "(?i", "(?m", "(?s", "(?x", "(?u", "(?-", "[[:", "\\A", "\\z", "\\Z", "\\<", "\\>",
    "\\h", "\\x{",
];

/// Whether native code can tell that JS accepts `source`; a no here defers to TypeScript, and is not proof JS rejects it.
pub(crate) fn regex_compiles(source: &str) -> bool {
    !RUST_ONLY.iter().any(|item| source.contains(item)) && regex::Regex::new(source).is_ok()
}

/// `RegExp.prototype.source`: an empty pattern is `(?:)`, an unescaped `/` outside a class and line terminators are escaped.
pub(crate) fn regex_source(source: &str) -> String {
    if source.is_empty() {
        return "(?:)".to_owned();
    }

    let mut out = String::with_capacity(source.len());
    let mut escaped = false;
    let mut in_class = false;

    for ch in source.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '/' if !escaped && !in_class => out.push_str("\\/"),
            _ => out.push(ch),
        }

        escaped = ch == '\\' && !escaped;

        if !escaped {
            match ch {
                '[' => in_class = true,
                ']' => in_class = false,
                _ => {}
            }
        }
    }

    out
}

/// `/^(\d+(?:\.\d+)?)\s*(unit)?$/i` over a trimmed string: the number and the lower-cased unit.
#[expect(
    clippy::string_slice,
    reason = "the indices come from ASCII-digit scans, so they sit on char boundaries"
)]
pub(crate) fn number_with_unit(text: &str) -> Option<(f64, String)> {
    let text = text.trim();
    let int_end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());

    if int_end == 0 {
        return None;
    }

    let mut end = int_end;
    let rest = &text[int_end..];

    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(frac.len());

        if digits > 0 {
            end = int_end.saturating_add(1).saturating_add(digits);
        }
    }

    let number: f64 = text[..end].parse().ok()?;

    Some((number, text[end..].trim_start().to_lowercase()))
}
