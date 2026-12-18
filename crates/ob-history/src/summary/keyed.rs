//! The insertion-ordered keyed object the tallies sit in.

use indexmap::IndexMap;
use serde_json::Value;

/// An object keyed by name, in the order the keys were first inserted.
#[derive(Debug, Clone)]
pub struct Keyed<Kind>(pub(super) IndexMap<String, Kind>);

impl<Kind> Default for Keyed<Kind> {
    fn default() -> Self {
        Self(IndexMap::new())
    }
}

impl<Kind> Keyed<Kind> {
    /// The entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Kind)> {
        self.0.iter().map(|(key_x, val)| (key_x.as_str(), val))
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Kind> {
        self.0.get(key)
    }

    /// The value of `key`, made by `make` and appended when absent.
    pub fn entry(&mut self, key: &str, make: impl FnOnce() -> Kind) -> &mut Kind {
        self.0.entry(key.to_owned()).or_insert_with(make)
    }

    /// As a JSON object.
    pub fn to_json(&self, one: impl Fn(&Kind) -> Value) -> Value {
        Value::Object(
            self.0
                .iter()
                .map(|(key_x, val)| (key_x.clone(), one(val)))
                .collect(),
        )
    }
}
