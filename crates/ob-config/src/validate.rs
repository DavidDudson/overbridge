//! A small JSON Schema walker for the section schemas `ob-section` generates. It reads only the keywords schemars emits
//! for these structs (subschemas are inlined).

use regex::Regex;
use serde_json::Value;

use crate::js::suggest;

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

const fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "list",
        Value::Object(_) => "mapping",
    }
}

fn type_matches(name: &str, value: &Value) -> bool {
    match (name, value) {
        ("null", Value::Null)
        | ("boolean", Value::Bool(_))
        | ("number", Value::Number(_))
        | ("string", Value::String(_))
        | ("array", Value::Array(_))
        | ("object", Value::Object(_)) => true,
        ("integer", Value::Number(number)) => {
            number.is_i64()
                || number.is_u64()
                || number.as_f64().is_some_and(|float| float.fract() == 0.0)
        }
        _ => false,
    }
}

fn types_of(schema: &Value) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn example_hint(schema: &Value) -> String {
    schema
        .get("examples")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .and_then(Value::as_str)
        .map_or_else(String::new, |example| format!(" such as {example}"))
}

/// Each problem line starts with its config path.
pub(crate) fn validate(schema: &Value, value: &Value, path: &str, out: &mut Vec<String>) {
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(branches)) = schema.get(key) {
            let fits = branches.iter().any(|branch| {
                let mut trial = Vec::new();
                validate(branch, value, path, &mut trial);

                trial.is_empty()
            });

            if !fits {
                out.push(format!(
                    "{path}: does not match any allowed shape (got {})",
                    kind_of(value)
                ));
            }

            return;
        }
    }

    let types = types_of(schema);

    if !types.is_empty() && !types.iter().any(|name| type_matches(name, value)) {
        let wanted = match types.as_slice() {
            ["string"] => format!("a string{}", example_hint(schema)),
            other => other.join(" or "),
        };
        out.push(format!("{path}: expected {wanted}, got {}", kind_of(value)));

        return;
    }

    if schema.get("const").is_some_and(|only| only != value) {
        out.push(format!("{path}: unknown value"));

        return;
    }

    if let Some(Value::Array(allowed)) = schema.get("enum")
        && !allowed.contains(value)
    {
        let names: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
        let hint = value
            .as_str()
            .and_then(|text| suggest(text, &names))
            .map_or_else(
                || format!(" (one of {})", names.join(", ")),
                |near| format!(", did you mean '{near}'?"),
            );
        out.push(format!("{path}: unknown value{hint}"));

        return;
    }

    match value {
        Value::String(text) => check_string(schema, text, path, out),
        Value::Number(number) => check_number(schema, number.as_f64(), path, out),
        Value::Array(items) => check_list(schema, items, path, out),
        Value::Object(map) => check_mapping(schema, map, path, out),
        Value::Null | Value::Bool(_) => {}
    }
}

fn check_string(schema: &Value, text: &str, path: &str, out: &mut Vec<String>) {
    let Some(pattern) = schema.get("pattern").and_then(Value::as_str) else {
        return;
    };

    if Regex::new(pattern).is_ok_and(|compiled| !compiled.is_match(text)) {
        let why = example_hint(schema).strip_prefix(" such as ").map_or_else(
            || format!("must match {pattern}"),
            |example| format!("write it like {example}"),
        );
        out.push(format!("{path}: \"{text}\" is not valid ({why})"));
    }
}

fn check_number(schema: &Value, number: Option<f64>, path: &str, out: &mut Vec<String>) {
    let Some(number) = number else {
        return;
    };

    if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
        && number < min
    {
        out.push(format!("{path}: {number} is below the minimum {min}"));
    }

    if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
        && number > max
    {
        out.push(format!("{path}: {number} is above the maximum {max}"));
    }
}

fn check_list(schema: &Value, items: &[Value], path: &str, out: &mut Vec<String>) {
    if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
        && u64::try_from(items.len()).is_ok_and(|len| len < min)
    {
        out.push(format!("{path}: needs at least {min} entries"));
    }

    if let Some(item_schema) = schema.get("items") {
        for (idx, item) in items.iter().enumerate() {
            validate(item_schema, item, &format!("{path}[{idx}]"), out);
        }
    }
}

fn check_mapping(
    schema: &Value,
    map: &serde_json::Map<String, Value>,
    path: &str,
    out: &mut Vec<String>,
) {
    let props = schema.get("properties").and_then(Value::as_object);
    let extra = schema.get("additionalProperties");

    for (key, child) in map {
        let here = join(path, key);

        if let Some(known) = props.and_then(|all| all.get(key)) {
            validate(known, child, &here, out);
        } else if let Some(extra @ Value::Object(_)) = extra {
            validate(extra, child, &here, out);
        } else if extra == Some(&Value::Bool(false)) {
            let names: Vec<&str> =
                props.map_or_else(Vec::new, |all| all.keys().map(String::as_str).collect());
            let hint = suggest(key, &names).map_or_else(
                || format!(" (allowed: {})", names.join(", ")),
                |near| format!(", did you mean '{near}'?"),
            );
            out.push(format!("{here}: unknown key{hint}"));
        }
    }

    if let Some(Value::Array(required)) = schema.get("required") {
        for key in required.iter().filter_map(Value::as_str) {
            if !map.contains_key(key) {
                out.push(format!("{}: missing required key", join(path, key)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::validate;

    #[test]
    fn a_value_outside_every_const_branch_is_refused() {
        let schema = json!({"oneOf": [{"const": "push-tag"}, {"const": "every-merge"}]});
        let problems = |value| {
            let mut out = Vec::new();
            validate(&schema, &json!(value), "release.start", &mut out);
            out.len()
        };

        assert_eq!((problems("push-tag"), problems("weekly")), (0, 1));
    }
}
