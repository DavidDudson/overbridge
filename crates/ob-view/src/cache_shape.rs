//! Whether a workspace's top cache file has the shape its readers expect.

use serde_json::Value;

/// A value as the faults name it: `null`, `an array`, `a string`.
#[must_use]
pub const fn describe(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Array(_)) => "an array",
        Some(Value::Object(_)) => "an object",
        Some(Value::String(_)) => "a string",
        Some(Value::Number(_)) => "a number",
        Some(Value::Bool(_)) => "a boolean",
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Number,
    Flag,
    Map,
}

impl Kind {
    fn holds(self, value: &Value) -> bool {
        match self {
            Self::Text => value.is_string(),
            Self::Number => value.is_number(),
            Self::Flag => value.is_boolean(),
            Self::Map => value.is_object(),
        }
    }
}

/// The optional fields of a cache and the type each has when present, in the order they are checked.
const OPTIONAL: [(&str, Kind); 13] = [
    ("headline", Kind::Text),
    ("title", Kind::Text),
    ("message", Kind::Text),
    ("prsOpen", Kind::Flag),
    ("draftOnly", Kind::Flag),
    ("prActiveAt", Kind::Number),
    ("merged", Kind::Map),
    ("restCheckedAt", Kind::Number),
    ("branches", Kind::Map),
    ("buttons", Kind::Map),
    ("priority", Kind::Text),
    ("priorityIcon", Kind::Text),
    ("buttonRuns", Kind::Map),
];

/// Why a parsed cache file is not a top cache, or none when every field a pane reads has the right
/// type: the optional fields when present, and `links` and `at` always.
#[must_use]
pub fn top_cache_fault(raw: &Value) -> Option<String> {
    let Some(map) = raw.as_object() else {
        return Some(format!("expected a mapping, got {}", describe(Some(raw))));
    };
    let wrong =
        |field: &str, ok: bool| (!ok).then(|| format!("{field} is {}", describe(map.get(field))));

    OPTIONAL
        .iter()
        .find_map(|(field, kind)| {
            map.get(*field)
                .and_then(|value| wrong(field, kind.holds(value)))
        })
        .or_else(|| wrong("links", map.get("links").is_some_and(Value::is_array)))
        .or_else(|| wrong("at", map.get("at").is_some_and(Value::is_number)))
}
