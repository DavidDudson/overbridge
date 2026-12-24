//! The example file and the reference page, generated from the section schemas and defaults so neither can
//! drift from the structs. Both are checked in and compared by a test in the `ob` crate.

use std::fmt::Write as _;

use serde_json::Value;

use crate::sections::Registry;

/// One key of a section: its dotted path, depth, schema and default.
struct Key<'a> {
    path: String,
    depth: usize,
    schema: &'a Value,
    default: Option<&'a Value>,
    group: bool,
}

fn keys<'a>(
    schema: &'a Value,
    default: Option<&'a Value>,
    path: &str,
    depth: usize,
    out: &mut Vec<Key<'a>>,
) {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };

    for (name, child) in props {
        let here = format!("{path}.{name}");
        let value = default.and_then(|found| found.get(name));
        let group = child.get("properties").is_some();

        out.push(Key {
            path: here.clone(),
            depth,
            schema: child,
            default: value,
            group,
        });

        if group {
            keys(child, value, &here, depth.saturating_add(1), out);
        }
    }
}

fn description(schema: &Value) -> String {
    schema
        .get("description")
        .and_then(Value::as_str)
        .map_or_default(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn type_of(schema: &Value) -> String {
    let base = match schema.get("type") {
        Some(Value::String(name)) => name.clone(),
        Some(Value::Array(names)) => names
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" or "),
        Some(_) | None => "mapping".to_owned(),
    };
    let example = schema
        .get("examples")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .and_then(Value::as_str);

    match example {
        Some(shown) if base == "string" => format!("string (such as {shown})"),
        Some(_) | None => base,
    }
}

fn yaml_scalar(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Append formatted text; writing to a `String` cannot fail.
fn put(out: &mut String, args: std::fmt::Arguments<'_>) {
    out.write_fmt(args).unwrap_or_default();
}

fn example_section(out: &mut String, name: &str, schema: &Value, defaults: &Value) {
    put(out, format_args!("\n# {}\n{name}:\n", description(schema)));
    let mut found = Vec::new();
    keys(schema, Some(defaults), name, 1, &mut found);

    for key in found {
        let pad = "  ".repeat(key.depth);
        let leaf = key.path.rsplit('.').next().unwrap_or_default();
        put(out, format_args!("{pad}# {}\n", description(key.schema)));

        if key.group {
            put(out, format_args!("{pad}{leaf}:\n"));
        } else {
            let shown = key.default.map_or_else(|| "null".to_owned(), yaml_scalar);
            put(out, format_args!("{pad}{leaf}: {shown}\n"));
        }
    }
}

fn reference_section(out: &mut String, name: &str, schema: &Value, defaults: &Value) {
    let reload = schema
        .get("x-reload")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let from = if schema.get("x-scope").and_then(Value::as_str) == Some("root") {
        "the root config.yml only"
    } else {
        "the root config.yml and a repo's overbridge.yml"
    };
    put(
        out,
        format_args!(
            "\n## {name}\n\n{}\n\nReload: {reload}. Set from: {from}.\n\n| key | type | default | description |\n|---|---|---|---|\n",
            description(schema),
        ),
    );
    let mut found = Vec::new();
    keys(schema, Some(defaults), name, 1, &mut found);

    for key in found.iter().filter(|key| !key.group) {
        let shown = key
            .default
            .map_or_else(String::new, yaml_scalar)
            .replace('|', "\\|");
        put(
            out,
            format_args!(
                "| `{}` | {} | `{shown}` | {} |\n",
                key.path,
                type_of(key.schema),
                description(key.schema).replace('|', "\\|"),
            ),
        );
    }
}

/// A YAML file with every key of every section at its default, each under its description.
#[must_use]
pub fn example_yaml(registry: &Registry) -> String {
    let mut out = String::from(
        "# Generated from the section structs by `OB_CONFIG_BLESS=1 cargo test -p ob`. Do not edit.\n\
         # Every key is shown at its default. An empty config is valid: leave out what you do not change.\n",
    );

    for (name, schema, defaults) in registry.documented() {
        example_section(&mut out, name, &schema, &defaults);
    }

    out
}

/// A Markdown reference: one table per section with each key's type, default and description.
#[must_use]
pub fn reference_markdown(registry: &Registry) -> String {
    let mut out = String::from(
        "# Config sections reference\n\nGenerated from the section structs by `OB_CONFIG_BLESS=1 cargo test -p ob`. Do not edit. See [decisions/config-per-crate.md](decisions/config-per-crate.md).\n",
    );

    for (name, schema, defaults) in registry.documented() {
        reference_section(&mut out, name, &schema, &defaults);
    }

    out
}
