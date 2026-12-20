//! A workspace's top cache file, checked (`topCacheFault` and `readTopCacheChecked` of `src/top.ts`).

use serde_json::Value;

use crate::assemble::TopCache;

/// What reading a workspace's cache file gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileText {
    /// There is no file: a workspace that has not been refreshed yet.
    Missing,
    /// The file could not be read, and why.
    Unreadable(String),
    /// The file's text.
    Text(String),
}

/// A value as the faults name it: `null`, `an array`, `a string`.
pub(crate) const fn describe(value: Option<&Value>) -> &'static str {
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

/// The type a field must have.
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

/// Why a parsed cache file is not a top cache, or none when every field a pane reads has the right type: the optional fields
/// when present, and `links` and `at` always.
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

/// The cache file, checked: a missing file is the empty cache; an unreadable or misshapen one is the empty cache plus why, for that
/// workspace's card.
#[must_use]
pub fn read_top_cache(file: &FileText) -> (TopCache, Option<String>) {
    let empty = |fault: Option<String>| (TopCache::default(), fault);
    let text = match file {
        FileText::Missing => return empty(None),
        FileText::Unreadable(why) => return empty(Some(format!("top cache: {why}"))),
        FileText::Text(text) => text,
    };
    let raw: Value = match serde_json::from_str(text) {
        Ok(raw) => raw,
        Err(why) => return empty(Some(format!("top cache: {why}"))),
    };

    if let Some(fault) = top_cache_fault(&raw) {
        return empty(Some(format!("top cache: {fault}")));
    }

    serde_json::from_value(raw).map_or_else(
        |why| empty(Some(format!("top cache: {why}"))),
        |cache| (cache, None),
    )
}
