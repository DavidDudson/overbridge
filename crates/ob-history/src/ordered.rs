//! A JSON object read as a list, so the order of its keys survives.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};

/// The entries of a JSON object in the order the file lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered<Kind>(Vec<(String, Kind)>);

impl<Kind> Default for Ordered<Kind> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<Kind> Ordered<Kind> {
    /// An object of these entries.
    #[must_use]
    pub const fn from_entries(entries: Vec<(String, Kind)>) -> Self {
        Self(entries)
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Kind> {
        self.0
            .iter()
            .find(|(kind, _)| kind == key)
            .map(|(_, val)| val)
    }

    /// How many keys.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    /// The entries, first listed first.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Kind)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }

    /// Whether the object had no keys.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

struct EntryVisitor<Kind>(PhantomData<Kind>);

impl<'de, Kind: Deserialize<'de>> Visitor<'de> for EntryVisitor<Kind> {
    type Value = Ordered<Kind>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<First: MapAccess<'de>>(self, mut map: First) -> Result<Self::Value, First::Error> {
        let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(0));
        while let Some((key, value)) = map.next_entry::<String, Kind>()? {
            match entries.iter_mut().find(|(seen, _)| *seen == key) {
                Some(slot) => slot.1 = value,
                None => entries.push((key, value)),
            }
        }
        Ok(Ordered(entries))
    }
}

impl<'de, Kind: Deserialize<'de>> Deserialize<'de> for Ordered<Kind> {
    fn deserialize<De: Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        deserializer.deserialize_map(EntryVisitor(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn keys_keep_the_order_they_were_written_in() {
        let read: Ordered<u8> = serde_json::from_str(r#"{"b":1,"a":2,"c":3}"#).unwrap();
        let keys: Vec<&str> = read.iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["b", "a", "c"]);
    }

    #[test]
    fn a_duplicate_key_keeps_its_first_place_and_its_last_value_like_json_parse() {
        let read: Ordered<u8> = serde_json::from_str(r#"{"a":1,"b":3,"a":2}"#).unwrap();
        let entries: Vec<(&str, u8)> = read.iter().map(|(key, value)| (key, *value)).collect();
        assert_eq!(entries, [("a", 2), ("b", 3)]);
    }
}
