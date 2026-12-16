//! A JSON value that keeps object keys in the order they arrived, writes numbers and strings as `JSON.stringify` does,
//! and reads a duplicate key as `JSON.parse` does (last value, first position). `serde_json::Value` sorts its keys, which would change the wire bytes.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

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
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// An object from `pairs`, in order.
    pub fn object<const N: usize>(pairs: [(&str, Self); N]) -> Self {
        Self::Obj(
            pairs
                .into_iter()
                .map(|(k, v)| (String::from(k), v))
                .collect(),
        )
    }

    /// A string value.
    pub fn text(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    /// The value of `key` in an object.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The text of a string value.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Whether this is an object (not an array, not null).
    pub const fn is_object(&self) -> bool {
        matches!(self, Self::Obj(_))
    }

    /// An object's keys, in order; none for any other value.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        let pairs: &[(String, Self)] = match self {
            Self::Obj(pairs) => pairs,
            _ => &[],
        };
        pairs.iter().map(|(k, _)| k.as_str())
    }

    /// `typeof`, for the scalar kinds an error message names.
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
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::Num(n) if n.is_finite() => out.push_str(&js::number_to_string(*n)),
            Self::Null | Self::Num(_) => out.push_str("null"),
            Self::Str(s) => write_string(s, out),
            Self::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Obj(pairs) => {
                out.push('{');
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// Set `key` in an ordered list of pairs: replaced in place when present, else added last.
pub fn insert_pair(pairs: &mut Vec<(String, Json)>, key: String, value: Json) {
    match pairs.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => pairs.push((key, value)),
    }
}

fn write_string(s: &str, out: &mut String) {
    // serde_json escapes what JSON.stringify does: quote, backslash and controls (b f n r t, else a 4-digit hex escape)
    if let Ok(quoted) = serde_json::to_string(s) {
        out.push_str(&quoted);
    }
}

impl From<bool> for Json {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Self::Str(String::from(s))
    }
}

impl From<String> for Json {
    fn from(s: String) -> Self {
        Self::Str(s)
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

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
        Ok(Json::Bool(v))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "JavaScript reads every number as a double"
    )]
    fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
        Ok(Json::Num(v as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "JavaScript reads every number as a double"
    )]
    fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
        Ok(Json::Num(v as f64))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
        Ok(Json::Num(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<Json, E> {
        Ok(Json::Str(String::from(v)))
    }

    fn visit_string<E>(self, v: String) -> Result<Json, E> {
        Ok(Json::Str(v))
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_none<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Json, D::Error> {
        Json::deserialize(d)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();

        while let Some(item) = seq.next_element()? {
            items.push(item);
        }

        Ok(Json::Arr(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut pairs = Vec::new();

        while let Some((k, v)) = map.next_entry::<String, Json>()? {
            insert_pair(&mut pairs, k, v);
        }

        Ok(Json::Obj(pairs))
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(JsonVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn keys_keep_their_order_and_a_duplicate_keeps_its_first_place() {
        let v = Json::parse(r#"{"z":1,"a":{"y":[1,2.50,1e21]},"z":2}"#).unwrap();
        assert_eq!(v.stringify(), r#"{"z":2,"a":{"y":[1,2.5,1e+21]}}"#);
    }

    #[test]
    fn strings_escape_as_json_stringify_does() {
        let v = Json::text("a\"b\\c\n\x01\x7fé");
        let want = format!("\"a\\\"b\\\\c\\n{}u0001\x7fé\"", '\\');
        assert_eq!(v.stringify(), want);
    }

    #[test]
    fn a_non_finite_number_is_null() {
        assert_eq!(Json::Num(f64::INFINITY).stringify(), "null");
    }

    #[test]
    fn object_helpers() {
        let v = Json::object([("a", Json::from(true)), ("b", Json::Null)]);
        assert_eq!(v.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert!(v.is_object());
        assert_eq!(v.get("a"), Some(&Json::Bool(true)));
        assert_eq!(Json::Arr(vec![]).keys().count(), 0);
    }
}
