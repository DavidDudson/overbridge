//! The guard refuses to ship while a workspace's question is unanswered.

use ob_guard::Verdict;
use ob_guard::decide::decide;
use ob_guard::unanswered::{UNANSWERED_REASON, set};
use ob_proto::hook;
use serde_json::json;

#[test]
fn a_marked_workspace_is_refused_a_push() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("config.yml"), "version: 1\n")?;
    set(&root.path().join(".overbridge"), "ws1")?;
    let call: hook::Input = serde_json::from_value(json!({
        "hook_event_name": "PreToolUse", "cwd": root.path().join("ws1"), "tool_name": "Bash",
        "tool_input": { "command": "git push" },
    }))?;
    let vars = |key: &str| match key {
        "HOME" => Some("/home/u".to_owned()),
        "OVERBRIDGE_ROOT" => Some(root.path().to_string_lossy().into_owned()),
        "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
        _ => None,
    };

    let verdict = decide(&call, &vars, ob_provider::Registry::new(&[]), 0).verdict;

    assert_eq!(verdict, Verdict::Block(UNANSWERED_REASON.to_owned()));

    Ok(())
}
