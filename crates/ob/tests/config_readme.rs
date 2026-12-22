//! Every top-level key of `overbridge.schema.json` and `config.schema.json` is named in the manual (`docs/manual.md`).

use std::path::PathBuf;

use serde_json::Value;

fn repo_file(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn top_level_keys(rel: &str) -> Result<Vec<String>, String> {
    let text =
        std::fs::read_to_string(repo_file(rel)).map_err(|error| format!("{rel}: {error}"))?;
    let schema: Value = serde_json::from_str(&text).map_err(|error| format!("{rel}: {error}"))?;
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{rel}: no properties"))?;

    Ok(properties.keys().cloned().collect())
}

/// A key is documented when the manual names it as a code span (`key`, `key.sub`, `key: value`) or a YAML line (`key:`).
fn documented(readme: &str, key: &str) -> bool {
    [
        format!("`{key}`"),
        format!("`{key}."),
        format!("`{key}:"),
        format!("\n{key}:"),
        format!("\n  {key}:"),
    ]
    .iter()
    .any(|needle| readme.contains(needle.as_str()))
}

#[test]
fn the_manual_names_every_schema_key() -> Result<(), String> {
    let readme =
        std::fs::read_to_string(repo_file("docs/manual.md")).map_err(|error| error.to_string())?;
    let mut missing = Vec::new();

    for rel in ["overbridge.schema.json", "config.schema.json"] {
        for key in top_level_keys(rel)? {
            if !documented(&readme, &key) {
                missing.push(format!("{rel}: {key}"));
            }
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "docs/manual.md does not name: {}",
            missing.join(", ")
        ))
    }
}
