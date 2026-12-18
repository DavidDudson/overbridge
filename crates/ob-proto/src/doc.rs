//! A parsed file that writes back as it was read.
//!
//! The TypeScript writers emit keys in the order the code set them, which differs from record to record and
//! from a struct's field order. `Doc` keeps the keys as read and writes the typed value back in that order
//! (keys it did not read follow, in the type's order), so an unchanged file serializes byte for byte.

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// A typed value and the shape of the text it was parsed from.
#[derive(Debug, Clone)]
pub struct Doc<T> {
    value: T,
    shape: Value,
}

impl<T: DeserializeOwned + Serialize> Doc<T> {
    /// Parses `text` as `T`.
    ///
    /// # Errors
    /// The text is not JSON or does not fit `T`.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let shape: Value = serde_json::from_str(text)?;
        let value = serde_json::from_value(shape.clone())?;
        Ok(Self { value, shape })
    }

    /// The typed record.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// The document with `change` applied to the typed record; the keys keep the order the text had.
    #[must_use]
    pub fn map(self, change: impl FnOnce(T) -> T) -> Self {
        Self {
            value: change(self.value),
            shape: self.shape,
        }
    }

    /// A new document: its keys follow `T`'s field order.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self {
            value,
            shape: Value::Null,
        }
    }

    /// The value as JSON, keys in the order the text had them.
    ///
    /// # Errors
    /// `T` does not serialize.
    pub fn to_value(&self) -> Result<Value, serde_json::Error> {
        Ok(align(serde_json::to_value(&self.value)?, &self.shape))
    }

    /// Compact JSON, as `JSON.stringify(value)` prints it (no trailing newline).
    ///
    /// # Errors
    /// `T` does not serialize.
    pub fn to_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.to_value()?)
    }

    /// Two-space JSON, as `JSON.stringify(value, null, 2)` prints it (no trailing newline).
    ///
    /// # Errors
    /// `T` does not serialize.
    pub fn to_string_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.to_value()?)
    }
}

/// `new` with its keys in `like`'s order, at every depth; arrays line up by index.
fn align(new: Value, like: &Value) -> Value {
    match (new, like) {
        (Value::Object(mut new), Value::Object(like)) => {
            let mut out = Map::new();
            for (key, shape) in like {
                if let Some(value) = new.shift_remove(key) {
                    out.insert(key.clone(), align(value, shape));
                } else if shape.is_null() {
                    // a key the text held as `null` reads as an absent optional; write it back as it was
                    out.insert(key.clone(), Value::Null);
                }
            }
            for (key, value) in new {
                out.insert(key, value);
            }
            Value::Object(out)
        }
        (Value::Array(items), Value::Array(shapes)) => Value::Array(
            items
                .into_iter()
                .enumerate()
                .map(|(index, item)| match shapes.get(index) {
                    Some(shape) => align(item, shape),
                    None => item,
                })
                .collect(),
        ),
        (new, _) => new,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extra::Extra;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde::Deserialize;

    #[derive(Debug, Serialize, Deserialize)]
    struct Rec {
        #[serde(rename = "a")]
        first: u64,
        #[serde(rename = "b")]
        second: Option<String>,
        #[serde(flatten)]
        extra: Extra,
    }

    #[rstest]
    #[case::own_order(r#"{"a":1,"b":"x"}"#)]
    #[case::swapped(r#"{"b":"x","a":1}"#)]
    #[case::extra_between(r#"{"a":1,"zz":{"y":1,"x":[2,{"q":1,"p":2}]},"b":"x"}"#)]
    #[case::extra_first(r#"{"later":true,"b":"x","a":1}"#)]
    fn unchanged_text_writes_back_unchanged(#[case] text: &str) {
        let doc: Doc<Rec> = Doc::parse(text).unwrap();
        assert_eq!(doc.to_string().unwrap(), text);
    }

    #[test]
    fn a_null_the_type_reads_as_absent_is_written_back() {
        let doc: Doc<Rec> = Doc::parse(r#"{"a":1,"b":null,"gone":null}"#).unwrap();
        assert_eq!(doc.to_string().unwrap(), r#"{"a":1,"b":null,"gone":null}"#);
    }

    #[test]
    fn a_new_document_follows_the_types_field_order() {
        let doc = Doc::new(Rec {
            first: 1,
            second: Some("x".into()),
            extra: Extra::new(),
        });
        assert_eq!(doc.to_string().unwrap(), r#"{"a":1,"b":"x"}"#);
    }

    #[test]
    fn a_new_key_follows_the_old_ones() {
        let mut doc: Doc<Rec> = Doc::parse(r#"{"b":null,"a":1}"#).unwrap();
        doc.value.second = Some("x".into());
        doc.value.extra.insert("n".into(), 1.into());
        assert_eq!(doc.to_string().unwrap(), r#"{"b":"x","a":1,"n":1}"#);
    }

    #[test]
    fn pretty_matches_js_two_space_output() {
        let doc: Doc<Rec> = Doc::parse(r#"{"b":"x","a":1,"e":{},"l":[]}"#).unwrap();
        assert_eq!(
            doc.to_string_pretty().unwrap(),
            "{\n  \"b\": \"x\",\n  \"a\": 1,\n  \"e\": {},\n  \"l\": []\n}"
        );
    }
}
