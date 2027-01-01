//! A JSON object read as a list, so key order survives.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered<Elem>(Vec<(String, Elem)>);

impl<Elem> Default for Ordered<Elem> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<Elem> Ordered<Elem> {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Elem)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }

    /// # Errors
    /// The first one `change` returns.
    pub(crate) fn try_map<Fault>(
        self,
        change: impl Fn(&str, Elem) -> Result<Elem, Fault>,
    ) -> Result<Self, Fault> {
        self.0
            .into_iter()
            .map(|(key, value)| change(&key, value).map(|value| (key, value)))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// The entries of `entries`, whose keys are already unique.
    pub(crate) fn unique(entries: impl IntoIterator<Item = (String, Elem)>) -> Self {
        Self(entries.into_iter().collect())
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

struct EntryVisitor<Elem>(PhantomData<Elem>);

impl<'de, Elem: Deserialize<'de>> Visitor<'de> for EntryVisitor<Elem> {
    type Value = Ordered<Elem>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<Alpha: MapAccess<'de>>(self, mut map: Alpha) -> Result<Self::Value, Alpha::Error> {
        let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(0));
        while let Some((key, value)) = map.next_entry::<String, Elem>()? {
            match entries.iter_mut().find(|(seen, _)| *seen == key) {
                Some(slot) => slot.1 = value,
                None => entries.push((key, value)),
            }
        }
        Ok(Ordered(entries))
    }
}

impl<'de, Elem: Deserialize<'de>> Deserialize<'de> for Ordered<Elem> {
    fn deserialize<Data: Deserializer<'de>>(deserializer: Data) -> Result<Self, Data::Error> {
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
