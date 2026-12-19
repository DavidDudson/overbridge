//! Globs against what `Bun.Glob` matched over the same paths (`tests/golden/review-plan/globs.json`).

use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::Value;

use super::glob::Glob;

#[test]
fn globs_match_what_bun_matched() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-plan/globs.json");
    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json");
    let paths: Vec<&str> = golden["paths"]
        .as_array()
        .expect("paths")
        .iter()
        .map(|item| item.as_str().expect("text"))
        .collect();

    for (pattern, matched) in golden["matches"].as_object().expect("matches") {
        let Some(glob) = Glob::new(pattern) else {
            assert!(pattern.starts_with('!'), "{pattern} should compile");
            continue;
        };
        let wanted: Vec<&str> = matched
            .as_array()
            .expect("list")
            .iter()
            .map(|item| item.as_str().expect("text"))
            .collect();
        let got: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|candidate| glob.matches(candidate))
            .collect();

        assert_eq!(got, wanted, "{pattern}");
    }
}
