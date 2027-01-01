//! The checked-in `proto/` tree against this crate: schemas are generated from the Rust types,
//! fixtures must parse as them.
//! `OB_PROTO_BLESS=1 cargo test -p ob-proto` rewrites `proto/schemas`.

use std::path::{Path, PathBuf};

use ob_proto::{hook, schema};
use ob_testkit::{fixture, read_json, repo_root};
use pretty_assertions::assert_eq;

fn schema_path(name: &str) -> PathBuf {
    repo_root()
        .join("proto")
        .join("schemas")
        .join(format!("{name}.schema.json"))
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "golden-file test: reads and blesses the checked-in schema files"
)]
fn checked_in_schemas_match_the_rust_types() {
    for (name, schema) in schema::all() {
        let want = serde_json::to_string_pretty(&schema).unwrap() + "\n";
        let path = schema_path(name);

        if std::env::var_os("OB_PROTO_BLESS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &want).unwrap();
        }

        // byte-exact: `schema::all` sorts keys, so a workspace build (ob-provider-github-run enables serde_json's
        // `preserve_order`) and a single-crate build agree
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            want,
            "{name}: run OB_PROTO_BLESS=1 cargo test -p ob-proto"
        );
    }
}

/// Every `required` list under `node`, outside its `$defs`.
fn required_in(node: &serde_json::Value) -> Vec<String> {
    match node {
        serde_json::Value::Object(map) => map
            .iter()
            .filter(|(key, _)| *key != "$defs")
            .flat_map(|(key, value)| match (key.as_str(), value.as_array()) {
                ("required", Some(names)) => names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect(),
                (_, _) => required_in(value),
            })
            .collect(),
        serde_json::Value::Array(items) => items.iter().flat_map(required_in).collect(),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => Vec::new(),
    }
}

/// A GUI reads an older server's replies under the same `SCHEMA_VERSION`, so a field added to a type must be optional to read.
#[test]
fn no_gui_type_requires_a_field_it_did_not_before() {
    let pinned = read_json(&fixture("gui-required.json")).unwrap();

    let added: Vec<String> = schema::all()
        .into_iter()
        .filter(|(name, _)| name.starts_with("gui-"))
        .flat_map(|(_, schema)| {
            let root = schema["title"].as_str().unwrap_or_default().to_owned();
            let defs = schema["$defs"].as_object().cloned().unwrap_or_default();
            std::iter::once((root, schema))
                .chain(defs)
                .collect::<Vec<_>>()
        })
        .flat_map(|(name, body)| {
            pinned[&name].as_array().map_or_else(
                || vec![format!("{name} (not listed)")],
                |known| {
                    required_in(&body)
                        .into_iter()
                        .filter(|field| !known.iter().any(|pin| pin == field.as_str()))
                        .map(|field| format!("{name}.{field}"))
                        .collect()
                },
            )
        })
        .collect();

    assert_eq!(
        added,
        Vec::<String>::new(),
        "add #[serde(default)] to an added field, or bump SCHEMA_VERSION; list a new type in proto/fixtures/gui-required.json"
    );
}

#[test]
fn guard_fixtures_parse_and_round_trip() {
    let files = json_files(&fixture("guard"));
    assert!(files.len() >= 40, "guard fixtures: {}", files.len());

    for path in files {
        let fx = read_json(&path).unwrap();
        let input: hook::Input = serde_json::from_value(fx["input"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&input).unwrap(),
            fx["input"],
            "{}",
            path.display()
        );
        let verdict: hook::Decision = serde_json::from_value(fx["expect"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&verdict).unwrap(),
            fx["expect"],
            "{}",
            path.display()
        );
    }
}

#[test]
fn hook_fixtures_parse_and_round_trip() {
    let files = json_files(&fixture("hook"));
    assert!(files.len() >= 12, "hook fixtures: {}", files.len());

    for path in files {
        let fx = read_json(&path).unwrap();
        let input: hook::Input = serde_json::from_value(fx["input"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&input).unwrap(),
            fx["input"],
            "{}",
            path.display()
        );
        assert!(
            fx["expect"]["files"].is_object(),
            "{} records its file effects",
            path.display()
        );
    }
}

#[test]
fn mcp_fixtures_are_json_rpc() {
    for path in json_files(&fixture("mcp")) {
        let fx = read_json(&path).unwrap();
        let replies = fx["expect"].as_array().unwrap();
        assert!(
            replies.iter().all(|reply| reply["jsonrpc"] == "2.0"),
            "{} holds JSON-RPC replies",
            path.display()
        );
    }
}
