//! The checked-in `proto/` tree against this crate: schemas are generated from the Rust types,
//! fixtures are recorded from the TypeScript implementation and must parse as them.
//! `OB_PROTO_BLESS=1 cargo test -p ob-proto` rewrites `proto/schemas`.

use std::path::{Path, PathBuf};

use ob_proto::{HookDecision, HookInput, schema};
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
        if path.extension().is_some_and(|x| x == "json") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn checked_in_schemas_match_the_rust_types() {
    for (name, schema) in schema::all() {
        let want = serde_json::to_string_pretty(&schema).unwrap() + "\n";
        let path = schema_path(name);

        if std::env::var_os("OB_PROTO_BLESS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &want).unwrap();
        }

        // compared as values: another workspace member turns on serde_json's `preserve_order`, which
        // changes key order in a workspace build but not the schema
        let have: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_default())
                .unwrap_or(serde_json::Value::Null);
        assert_eq!(
            have,
            serde_json::to_value(&schema).unwrap(),
            "{name}: run OB_PROTO_BLESS=1 cargo test -p ob-proto"
        );
    }
}

#[test]
fn guard_fixtures_parse_and_round_trip() {
    let files = json_files(&fixture("guard"));
    assert!(files.len() >= 40, "guard fixtures: {}", files.len());

    for path in files {
        let fx = read_json(&path).unwrap();
        let input: HookInput = serde_json::from_value(fx["input"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&input).unwrap(),
            fx["input"],
            "{}",
            path.display()
        );
        let verdict: HookDecision = serde_json::from_value(fx["expect"].clone()).unwrap();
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
        let input: HookInput = serde_json::from_value(fx["input"].clone()).unwrap();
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
            replies.iter().all(|r| r["jsonrpc"] == "2.0"),
            "{} holds JSON-RPC replies",
            path.display()
        );
    }
}
