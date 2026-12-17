//! The insertion-ordered keyed object the tallies sit in.

use serde_json::Value;

use crate::num::last_index;

/// An object keyed by name, in the order the keys were first inserted.
#[derive(Debug, Clone)]
pub struct Keyed<Kind>(pub(super) Vec<(String, Kind)>);

impl<Kind> Default for Keyed<Kind> {
    fn default() -> Self {
        Self(Vec::new())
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
        self.0
            .iter()
            .find(|(key_x, _)| key_x == key)
            .map(|(_, val)| val)
    }

    /// The value of `key`, made by `make` and appended when absent.
    #[expect(
        clippy::indexing_slicing,
        reason = "the index comes from position() or from the length after a push"
    )]
    pub fn entry(&mut self, key: &str, make: impl FnOnce() -> Kind) -> &mut Kind {
        let at = self
            .0
            .iter()
            .position(|(key_x, _)| key_x == key)
            .unwrap_or_else(|| {
                self.0.push((key.to_owned(), make()));
                last_index(&self.0)
            });
        &mut self.0[at].1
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
