//! A JSON value that keeps object keys in the order they arrived.
//!
//! It writes numbers and strings as `JSON.stringify` does,
//! and reads a duplicate key as `JSON.parse` does (last value, first position). `serde_json::Value` sorts its keys, which would change the wire bytes.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use ob_units::Count;

use crate::js;

/// One JSON value. Numbers are doubles, as in JavaScript.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Self>),
    Obj(Vec<(String, Self)>),
}

impl Json {
    /// Parse one JSON document.
    ///
    /// # Errors
    ///
    /// Returns the `serde_json` error when `text` is not valid JSON.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// An object from `pairs`, in order.
    #[must_use]
    pub fn object<const COUNT: usize>(pairs: [(&str, Self); COUNT]) -> Self {
        Self::Obj(
            pairs
                .into_iter()
                .map(|(kind, val)| (String::from(kind), val))
                .collect(),
        )
    }

    /// A string value.
    pub fn text(string: impl Into<String>) -> Self {
        Self::Str(string.into())
    }

    /// The value of `key` in an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(pairs) => pairs
                .iter()
                .find(|(kind, _)| kind == key)
                .map(|(_, val)| val),
            Self::Null | Self::Bool(_) | Self::Num(_) | Self::Str(_) | Self::Arr(_) => None,
        }
    }

    /// The text of a string value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(string) => Some(string),
            Self::Null | Self::Bool(_) | Self::Num(_) | Self::Arr(_) | Self::Obj(_) => None,
        }
    }

    /// Whether this is an object (not an array, not null).
    #[must_use]
    pub const fn is_object(&self) -> bool {
        matches!(self, Self::Obj(_))
    }

    /// An object's keys, in order; none for any other value.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        let pairs: &[(String, Self)] = match self {
            Self::Obj(pairs) => pairs,
            Self::Null | Self::Bool(_) | Self::Num(_) | Self::Str(_) | Self::Arr(_) => &[],
        };
        pairs.iter().map(|(kind, _)| kind.as_str())
    }

    /// `typeof`, for the scalar kinds an error message names.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Num(_) => "number",
            Self::Str(_) => "string",
            Self::Arr(_) | Self::Obj(_) => "object",
        }
    }

    /// `JSON.stringify(self)`.
    #[must_use]
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Bool(byte) => out.push_str(if *byte { "true" } else { "false" }),
            Self::Num(name) if name.is_finite() => out.push_str(&js::number_to_string(*name)),
            Self::Null | Self::Num(_) => out.push_str("null"),
            Self::Str(string) => write_string(string, out),
            Self::Arr(items) => write_array(items, out),
            Self::Obj(pairs) => write_object(pairs, out),
        }
    }
}

/// Set `key` in an ordered list of pairs: replaced in place when present, else added last.
pub fn insert_pair(pairs: &mut Vec<(String, Json)>, key: String, value: Json) {
    match pairs.iter_mut().find(|(kind, _)| *kind == key) {
        Some(slot) => slot.1 = value,
        None => pairs.push((key, value)),
    }
}

fn write_array(items: &[Json], out: &mut String) {
    out.push('[');
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        item.write(out);
    }
    out.push(']');
}

fn write_object(pairs: &[(String, Json)], out: &mut String) {
    out.push('{');
    for (index, (kind, val)) in pairs.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_string(kind, out);
        out.push(':');
        val.write(out);
    }
    out.push('}');
}

fn write_string(string: &str, out: &mut String) {
    // serde_json escapes what JSON.stringify does: quote, backslash and controls (b f n r t, else a 4-digit hex escape)
    if let Ok(quoted) = serde_json::to_string(string) {
        out.push_str(&quoted);
    }
}

impl From<bool> for Json {
    fn from(byte: bool) -> Self {
        Self::Bool(byte)
    }
}

impl From<&str> for Json {
    fn from(string: &str) -> Self {
        Self::Str(String::from(string))
    }
}

impl From<String> for Json {
    fn from(string: String) -> Self {
        Self::Str(string)
    }
}

impl From<Vec<Self>> for Json {
    fn from(items: Vec<Self>) -> Self {
        Self::Arr(items)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<Failure>(self, val: bool) -> Result<Json, Failure> {
        Ok(Json::Bool(val))
    }

    fn visit_i64<Failure>(self, val: i64) -> Result<Json, Failure> {
        let magnitude = Count::from(val.unsigned_abs()).to_float();
        Ok(Json::Num(if val < 0 { -magnitude } else { magnitude }))
    }

    fn visit_u64<Failure>(self, val: u64) -> Result<Json, Failure> {
        Ok(Json::Num(Count::from(val).to_float()))
    }

    fn visit_f64<Failure>(self, val: f64) -> Result<Json, Failure> {
        Ok(Json::Num(val))
    }

    fn visit_str<Failure>(self, val: &str) -> Result<Json, Failure> {
        Ok(Json::Str(String::from(val)))
    }

    fn visit_string<Failure>(self, val: String) -> Result<Json, Failure> {
        Ok(Json::Str(val))
    }

    fn visit_unit<Failure>(self) -> Result<Json, Failure> {
        Ok(Json::Null)
    }

    fn visit_none<Failure>(self) -> Result<Json, Failure> {
        Ok(Json::Null)
    }

    fn visit_some<Data: Deserializer<'de>>(self, dir: Data) -> Result<Json, Data::Error> {
        Json::deserialize(dir)
    }

    fn visit_seq<Alpha: SeqAccess<'de>>(self, mut seq: Alpha) -> Result<Json, Alpha::Error> {
        let mut items = Vec::new();

        while let Some(item) = seq.next_element()? {
            items.push(item);
        }

        Ok(Json::Arr(items))
    }

    fn visit_map<Alpha: MapAccess<'de>>(self, mut map: Alpha) -> Result<Json, Alpha::Error> {
        let mut pairs = Vec::new();

        while let Some((kind, val)) = map.next_entry::<String, Json>()? {
            insert_pair(&mut pairs, kind, val);
        }

        Ok(Json::Obj(pairs))
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<Data: Deserializer<'de>>(dir: Data) -> Result<Self, Data::Error> {
        dir.deserialize_any(JsonVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn keys_keep_their_order_and_a_duplicate_keeps_its_first_place() {
        let val = Json::parse(r#"{"z":1,"a":{"y":[1,2.50,1e21]},"z":2}"#).unwrap();
        assert_eq!(val.stringify(), r#"{"z":2,"a":{"y":[1,2.5,1e+21]}}"#);
    }

    #[test]
    fn strings_escape_as_json_stringify_does() {
        let val = Json::text("a\"b\\c\n\x01\x7fé");
        let want = format!("\"a\\\"b\\\\c\\n{}u0001\x7fé\"", '\\');
        assert_eq!(val.stringify(), want);
    }

    #[test]
    fn a_non_finite_number_is_null() {
        assert_eq!(Json::Num(f64::INFINITY).stringify(), "null");
    }

    #[test]
    fn object_helpers() {
        let val = Json::object([("a", Json::from(true)), ("b", Json::Null)]);
        assert_eq!(val.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert!(val.is_object());
        assert_eq!(val.get("a"), Some(&Json::Bool(true)));
        assert_eq!(Json::Arr(vec![]).keys().count(), 0);
    }
}
