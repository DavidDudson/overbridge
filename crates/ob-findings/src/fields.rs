//! Reading the fields of a stored record with JavaScript semantics.

use serde_json::{Map, Value};

use crate::js;

/// Keeps key order, as `JSON.stringify` printed it.
pub(crate) type Object = Map<String, Value>;

pub(crate) fn text<'object>(object: &'object Object, key: &str) -> Option<&'object str> {
    object.get(key).and_then(Value::as_str)
}

pub(crate) fn number(object: &Object, key: &str) -> Option<f64> {
    object.get(key).and_then(Value::as_f64)
}

/// As a template literal prints it; a missing field is `undefined`.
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

/// `<ws>\0<id>`.
pub(crate) fn pair(object: &Object, id_key: &str) -> String {
    format!("{}\0{}", shown(object, "ws"), shown(object, id_key))
}

/// A stored record always has one.
pub(crate) fn at(object: &Object) -> f64 {
    number(object, "at").unwrap_or(0.0)
}

/// JavaScript truthiness.
pub(crate) fn truthy(value: f64) -> bool {
    value.abs() > 0.0
}
