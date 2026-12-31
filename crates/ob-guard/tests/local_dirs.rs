//! `guard.local-dirs`: who may read the listed folders, and how.

use std::path::Path;

use ob_guard::decide::decide;
use ob_guard::local_dirs::LocalAccess;
use ob_guard::{Ctx, Verdict, check};
use ob_proto::hook;
use rstest::rstest;
use serde_json::{Value, json};

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

const OWN: &str = "/home/u/.claude/projects/-w-ws1/s1/tool-results/a.txt";

fn blocked(granted: bool, tool: &str, input: &Value) -> Result<bool, serde_json::Error> {
    let ctx = Ctx {
        root: Path::new("/w").into(),
        ws: "ws1".into(),
        home: Path::new("/home/u").into(),
        local: LocalAccess {
            dirs: vec!["~/.claude/projects".into()],
            granted,
            claude_config: Path::new("/home/u/.claude").into(),
        },
        ..Ctx::default()
    };
    let call: hook::Input = serde_json::from_value(json!({
        "hook_event_name": "PreToolUse", "cwd": "/w/ws1/app", "tool_name": tool, "tool_input": input,
    }))?;

    Ok(matches!(check(&call, &ctx, WORDS), Verdict::Block(_)))
}

#[rstest]
#[case::read("Read", json!({ "file_path": "~/.claude/projects/p/s.jsonl" }), true, false)]
#[case::grep("Grep", json!({ "pattern": "x", "path": "~/.claude/projects" }), true, false)]
#[case::grep_above("Grep", json!({ "pattern": "x", "path": "/home/u" }), true, false)]
#[case::glob("Glob", json!({ "pattern": "~/.claude/**/*.jsonl" }), true, false)]
#[case::own_result("Read", json!({ "file_path": OWN }), false, false)]
#[case::other_result("Read", json!({ "file_path": "/home/u/.claude/projects/-w-ws2/s1/tool-results/a.txt" }), true, false)]
#[case::unlisted("Read", json!({ "file_path": "/home/u/.cargo/registry/lib.rs" }), false, false)]
#[case::write("Write", json!({ "file_path": "~/.claude/projects/p/s.jsonl", "content": "" }), true, true)]
#[case::bash("Bash", json!({ "command": "cat ~/.claude/projects/p/s.jsonl" }), true, true)]
#[case::bash_home_var("Bash", json!({ "command": "rg x $HOME/.claude/projects" }), true, true)]
#[case::bash_cd("Bash", json!({ "command": "cd ~/.claude/projects && ls" }), true, true)]
#[case::bash_request("Bash", json!({ "command": "overbridge request --why fix -- cp a ~/.claude/projects/p/a" }), false, false)]
#[case::bash_request_redirect("Bash", json!({ "command": "overbridge request --why fix -- cat a > ~/.claude/projects/p/a" }), true, true)]
#[case::bash_request_piped("Bash", json!({ "command": "overbridge request --why x -- true | cat ~/.claude/projects/p/a" }), true, true)]
#[case::bash_wildcard("Bash", json!({ "command": "cat ~/.clau*/proj?cts/p/a" }), true, true)]
#[case::bash_wildcard_elsewhere("Bash", json!({ "command": "ls /tmp/*.log" }), false, false)]
#[case::grep_root("Grep", json!({ "pattern": "x", "path": "/" }), true, false)]
#[case::glob_root("Glob", json!({ "pattern": "/**/*.jsonl" }), true, false)]
#[case::glob_climbing("Glob", json!({ "pattern": "../../home/u/.claude/projects/*", "path": "/w/ws1" }), true, false)]
#[case::start_direct("Bash", json!({ "command": "overbridge start app 5 --local-dir" }), true, true)]
#[case::start_requested("Bash", json!({ "command": "overbridge request --why x -- overbridge start app 5 --local-dir" }), false, false)]
fn a_listed_folder_is_read_only_by_a_local_dir_workspace(
    #[case] tool: &str,
    #[case] input: Value,
    #[case] unflagged: bool,
    #[case] flagged: bool,
) -> Result<(), serde_json::Error> {
    assert_eq!(
        (blocked(false, tool, &input)?, blocked(true, tool, &input)?),
        (unflagged, flagged)
    );

    Ok(())
}

#[rstest]
#[case::flagged(r#"{"workspaces":{"ws1":{"localDir":true,"repos":{}}}}"#, false)]
#[case::unflagged(r#"{"workspaces":{"ws1":{"repos":{}}}}"#, true)]
#[case::unreadable("{", true)]
fn the_workspace_record_grants_the_read(
    #[case] state: &str,
    #[case] refused: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    std::fs::create_dir_all(root.path().join(".overbridge"))?;
    std::fs::write(root.path().join(".overbridge/state.json"), state)?;
    std::fs::write(
        root.path().join("config.yml"),
        "version: 1\nguard:\n  local-dirs: [~/notes]\n",
    )?;
    let call: hook::Input = serde_json::from_value(json!({
        "hook_event_name": "PreToolUse", "cwd": root.path(), "tool_name": "Read",
        "tool_input": { "file_path": "/home/u/notes/a.md" },
    }))?;
    let vars = |key: &str| match key {
        "HOME" => Some("/home/u".to_owned()),
        "OVERBRIDGE_ROOT" => Some(root.path().to_string_lossy().into_owned()),
        "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
        _ => None,
    };

    let verdict = decide(&call, &vars, 0, ob_provider::registry![]).verdict;

    assert_eq!(matches!(verdict, Verdict::Block(_)), refused, "{verdict:?}");

    Ok(())
}

#[rstest]
#[case::read("Read", json!({ "file_path": "~/notes/a.md" }), true)]
#[case::bash("Bash", json!({ "command": "cat \"$HOME/notes/a.md\"" }), true)]
#[case::elsewhere("Read", json!({ "file_path": "/home/u/.cargo/registry/lib.rs" }), false)]
fn the_orchestrator_tab_never_reads_a_listed_folder(
    #[case] tool: &str,
    #[case] input: Value,
    #[case] refused: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    std::fs::write(
        root.path().join("config.yml"),
        "version: 1\nguard:\n  local-dirs: [~/notes]\n",
    )?;
    let call: hook::Input = serde_json::from_value(json!({
        "hook_event_name": "PreToolUse", "cwd": root.path(), "tool_name": tool, "tool_input": input,
    }))?;
    let vars = |key: &str| match key {
        "HOME" => Some("/home/u".to_owned()),
        "OVERBRIDGE_ROOT" => Some(root.path().to_string_lossy().into_owned()),
        "OVERBRIDGE_TAB" => Some("@root".to_owned()),
        _ => None,
    };

    let verdict = decide(&call, &vars, 0, ob_provider::registry![]).verdict;

    assert_eq!(
        matches!(&verdict, Verdict::Block(why) if why.contains("guard.local-dirs")),
        refused,
        "{verdict:?}"
    );

    Ok(())
}
