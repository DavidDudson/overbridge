//! Reading the fields of a stored record the way the TypeScript command read them.

use serde_json::{Map, Value};

use crate::js;

/// A stored record: a JSON object whose key order is kept, as `JSON.stringify` printed it.
pub(crate) type Object = Map<String, Value>;

/// A string field; none when the key is missing or holds another type.
pub(crate) fn text<'object>(object: &'object Object, key: &str) -> Option<&'object str> {
    object.get(key).and_then(Value::as_str)
}

/// A number field.
pub(crate) fn number(object: &Object, key: &str) -> Option<f64> {
    object.get(key).and_then(Value::as_f64)
}

/// A field as a template literal prints it: a string as it is, a number as JavaScript prints it, a missing one as `undefined`.
pub(crate) fn shown(object: &Object, key: &str) -> String {
    match object.get(key) {
        None => "undefined".to_owned(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Number(value)) => value
            .as_f64()
            .map_or_else(|| "NaN".to_owned(), js::number_text),
        Some(other) => js::stringify(Some(other)),
    }
}

/// `<ws>\0<id>`: how a finding and a decision about it meet.
pub(crate) fn pair(object: &Object, id_key: &str) -> String {
    format!("{}\0{}", shown(object, "ws"), shown(object, id_key))
}

/// The time a record carries; a stored record always has one.
pub(crate) fn at(object: &Object) -> f64 {
    number(object, "at").unwrap_or(0.0)
}

/// JavaScript's truthiness of a number: not zero and not NaN.
pub(crate) fn truthy(value: f64) -> bool {
    value.abs() > 0.0
}
