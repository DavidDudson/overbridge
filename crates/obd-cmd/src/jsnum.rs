//! JSON as `JSON.stringify(value, null, 2)` writes it: a whole number has no fraction (`5`, never `5.0`).

use serde_json::{Number, Value};

/// `value` pretty-printed, with every whole float written as an integer.
pub(crate) fn pretty(value: Value) -> String {
    serde_json::to_string_pretty(&whole(value)).unwrap_or_default()
}

fn whole(value: Value) -> Value {
    match value {
        Value::Number(number) => Value::Number(integral(&number).unwrap_or(number)),
        Value::Array(items) => Value::Array(items.into_iter().map(whole).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, whole(item)))
                .collect(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    }
}

fn integral(number: &Number) -> Option<Number> {
    let float = number
        .as_f64()
        .filter(|float| number.is_f64() && float.fract() == 0.0 && float.abs() < 9e15)?;
    format!("{float:.0}").parse::<i64>().ok().map(Number::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn whole_floats_lose_their_fraction() {
        let value = serde_json::json!({"at": 1000.0, "share": 41.5, "count": 3, "rows": [2.0]});

        assert_eq!(
            pretty(value),
            "{\n  \"at\": 1000,\n  \"share\": 41.5,\n  \"count\": 3,\n  \"rows\": [\n    2\n  ]\n}"
        );
    }
}
