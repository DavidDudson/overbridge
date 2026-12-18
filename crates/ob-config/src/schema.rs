//! Which keys the config schemas know (`unknownKeyProblem` in `src/config-set.ts`).

use regex::Regex;
use serde_json::{Map, Value};

use crate::js::suggest;

/// The `config.schema.json` that ships with the CLI: the root config's keys.
const ROOT_SCHEMA: &str = include_str!("../../../config.schema.json");

/// The `overbridge.schema.json` that ships with the CLI: the keys of `defaults`, `owners.<owner>` and `repos.<name>`.
const LAYER_SCHEMA: &str = include_str!("../../../overbridge.schema.json");

/// Root config paths whose value is a layer in `overbridge.yml`'s format.
fn is_layer_path(path: &[&str]) -> bool {
    matches!(path, ["defaults"] | ["owners" | "repos", _])
}

fn resolve_ref<'a>(schema: &'a Value, docs: &[&'a Value]) -> &'a Value {
    let name = schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/$defs/"));
    let Some(name) = name else {
        return schema;
    };
    let target = docs
        .iter()
        .find_map(|doc| doc.get("$defs").and_then(|defs| defs.get(name)));

    target.map_or(schema, |found| resolve_ref(found, docs))
}

/// `schema` and the branches of its oneOf, anyOf and allOf, with every reference followed.
fn branches<'a>(schema: &'a Value, docs: &[&'a Value]) -> Vec<&'a Value> {
    let node = resolve_ref(schema, docs);
    let mut out = vec![node];

    for combinator in ["oneOf", "anyOf", "allOf"] {
        for branch in node
            .get(combinator)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            out.extend(branches(branch, docs));
        }
    }

    out
}

const SHAPE_KEYS: [&str; 10] = [
    "type",
    "$ref",
    "const",
    "enum",
    "properties",
    "patternProperties",
    "additionalProperties",
    "oneOf",
    "anyOf",
    "allOf",
];

/// A schema that says nothing about its value's shape accepts any key below it.
fn is_open(node: &Value) -> bool {
    SHAPE_KEYS.iter().all(|part| node.get(part).is_none())
}

/// The schema of `key` below `schema`: a named property, a matching pattern, `additionalProperties`, or open.
fn child_schema(schema: &Value, key: &str, docs: &[&Value]) -> Option<Value> {
    let nodes = branches(schema, docs);

    for node in &nodes {
        if let Some(child) = node.get("properties").and_then(|props| props.get(key)) {
            return Some(child.clone());
        }

        let patterned = node
            .get("patternProperties")
            .and_then(Value::as_object)
            .and_then(|patterns| {
                patterns
                    .iter()
                    .find(|(pattern, _)| Regex::new(pattern).is_ok_and(|regex| regex.is_match(key)))
            });

        if let Some((_, child)) = patterned {
            return Some(child.clone());
        }

        if let Some(extra) = node
            .get("additionalProperties")
            .filter(|extra| extra.is_object())
        {
            return Some(extra.clone());
        }
    }

    nodes
        .iter()
        .any(|node| is_open(node))
        .then(|| Value::Object(Map::new()))
}

fn known_keys(schema: &Value, docs: &[&Value]) -> Vec<String> {
    branches(schema, docs)
        .iter()
        .flat_map(|node| {
            node.get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|props| props.keys().cloned())
        })
        .collect()
}

fn merged(base: Option<&Value>, over: &Value, key: &str) -> Value {
    let mut out = base
        .and_then(|node| node.get(key))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if let Some(extra) = over.get(key).and_then(Value::as_object) {
        out.extend(extra.clone());
    }

    Value::Object(out)
}

/// A layer's schema: `overbridge.yml`'s keys plus the root-only keys the root schema lists for that layer.
fn layer_schema(root_node: &Value, layer: &Value, docs: &[&Value]) -> Value {
    let node = resolve_ref(root_node, docs);

    serde_json::json!({
        "type": "object",
        "properties": merged(Some(layer), node, "properties"),
        "patternProperties": merged(Some(layer), node, "patternProperties"),
        "additionalProperties": false,
    })
}

/// Why the root config schema does not know `path`, or none when it does.
#[must_use]
pub fn unknown_key_problem(path: &[&str]) -> Option<String> {
    let root_schema: Value = serde_json::from_str(ROOT_SCHEMA).ok()?;
    let layer: Value = serde_json::from_str(LAYER_SCHEMA).ok()?;
    let (root_schema, layer) = (&root_schema, &layer);

    let docs = [root_schema, layer];
    let mut schema = root_schema.clone();

    for (depth, key) in path.iter().enumerate() {
        let Some(child) = child_schema(&schema, key, &docs) else {
            let known = known_keys(&schema, &docs);
            let names: Vec<&str> = known.iter().map(String::as_str).collect();
            let hint = suggest(key, &names)
                .map_or_else(String::new, |near| format!(" (did you mean '{near}'?)"));
            let at = path
                .iter()
                .take(depth)
                .copied()
                .collect::<Vec<_>>()
                .join(".");
            let place = if at.is_empty() {
                String::new()
            } else {
                format!(" under {at}")
            };

            return Some(format!("unknown key '{key}'{place}{hint}"));
        };

        let walked: Vec<&str> = path.iter().take(depth.saturating_add(1)).copied().collect();

        schema = if is_layer_path(&walked) {
            layer_schema(&child, layer, &docs)
        } else {
            child
        };
    }

    None
}
