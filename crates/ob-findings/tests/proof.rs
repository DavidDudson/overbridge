//! Proof travels from `findings add` to the listing, and a bug without one is kept and marked.

use std::error::Error;

use ob_findings::{Env, run};
use pretty_assertions::assert_eq;
use serde_json::Value;

#[test]
fn a_bug_is_listed_with_its_proof_or_as_unproven() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let env = Env {
        meta: dir.path(),
        name: Some("w"),
        now_ms: 1_797_000_000_000,
    };
    let call = |words: &[&str]| {
        let argv: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

        run(&argv, &env).map_or_default(|reply| reply.stdout)
    };
    let items = r#"[
        {"source":"copilot","id":"a","recommendation":"x","category":"correctness","proof":" Save an empty name; nothing is saved "},
        {"source":"copilot","id":"b","recommendation":"x","category":"naming","bug":true},
        {"source":"copilot","id":"c","recommendation":"x","category":"naming"}
    ]"#;

    call(&["findings", "add", "--items", items]);
    let listed: Vec<Value> = serde_json::from_str(&call(&["findings", "ls", "--json"]))?;
    let mut shown: Vec<_> = listed
        .iter()
        .map(|one| {
            (
                one["id"].as_str().unwrap_or_default(),
                one["proof"].as_str(),
                one["unproven"].as_bool(),
            )
        })
        .collect();
    shown.sort_unstable();

    assert_eq!(
        shown,
        [
            ("a", Some("Save an empty name; nothing is saved"), None),
            ("b", None, Some(true)),
            ("c", None, None),
        ]
    );
    let text = call(&["findings", "ls"]);

    assert!(
        text.contains("\n    Proof: Save an empty name; nothing is saved"),
        "{text}"
    );
    assert!(text.contains("\n    Unproven: no trigger steps"), "{text}");

    Ok(())
}
