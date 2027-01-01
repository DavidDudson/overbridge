//! Every case in `proto/fixtures/orchestrator/cases.json` gets the same verdict from the orchestrator check.

use ob_guard::orchestrator::{self, OrchCtx};
use ob_guard::{NativeMode, Verdict};
use ob_proto::hook;
use ob_testkit::{fixture, read_json};
use serde_json::Value;

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

fn ctx_of(ctx_json: &Value) -> OrchCtx {
    let root = ctx_json["root"].as_str().unwrap_or_default();
    let native = ctx_json.get("native");
    let mode = match native.and_then(|name| name["mode"].as_str()) {
        Some("nudge") => NativeMode::Nudge,
        Some("ban") => NativeMode::Ban,
        _ => NativeMode::Off,
    };

    OrchCtx {
        root: root.into(),
        plans_dir: format!("{root}/.overbridge/orchestration/plans").into(),
        home: ctx_json["home"].as_str().unwrap_or_default().into(),
        gh_direct: ctx_json["nextMajor"].as_bool().unwrap_or(false).into(),
        native: mode,
        native_allow: native
            .and_then(|name| name["allow"].as_array())
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            }),
        native_loaded: native
            .and_then(|name| name["loaded"].as_bool())
            .unwrap_or(false),
    }
}

#[test]
fn replays_the_typescript_verdicts() {
    let cases = read_json(&fixture("orchestrator/cases.json")).unwrap();
    let cases = cases.as_array().unwrap();
    let mut wrong = Vec::new();

    for case in cases {
        let name = case["name"].as_str().unwrap_or_default();
        let input: hook::Input = serde_json::from_value(case["input"].clone()).unwrap();
        let want = match case["expect"]["verdict"].as_str() {
            Some("allow") => Verdict::Allow,
            Some("nudge") => {
                Verdict::Advice(case["expect"]["context"].as_str().unwrap().to_owned())
            }
            Some("block") => Verdict::Block(case["expect"]["reason"].as_str().unwrap().to_owned()),
            other => panic!("{name}: unexpected verdict {other:?}"),
        };
        let got = orchestrator::check(&input, &ctx_of(&case["ctx"]), WORDS);

        if got != want {
            wrong.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }

    assert!(cases.len() >= 200, "judged {} cases", cases.len());
    assert!(
        wrong.is_empty(),
        "{} of {} differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
}

fn bash(command: &str) -> Result<hook::Input, serde_json::Error> {
    serde_json::from_value(serde_json::json!({
        "hook_event_name": "PreToolUse",
        "cwd": "/w",
        "tool_name": "Bash",
        "tool_input": { "command": command }
    }))
}

#[test]
fn orchestrator_may_read_pr_checks_but_not_other_pr_actions() {
    let ctx = ctx_of(&serde_json::json!({ "root": "/w", "home": "/home/u" }));

    assert_eq!(
        orchestrator::check(&bash("overbridge pr checks --pr 7").unwrap(), &ctx, WORDS),
        Verdict::Allow
    );

    for blocked in ["overbridge pr reply T1", "overbridge pr-checks"] {
        assert!(
            matches!(
                orchestrator::check(&bash(blocked).unwrap(), &ctx, WORDS),
                Verdict::Block(_)
            ),
            "{blocked} should be blocked"
        );
    }
}

#[test]
fn orchestrator_refuses_what_the_audit_let_through() {
    let ctx = ctx_of(&serde_json::json!({ "root": "/w", "home": "/home/u" }));
    let tool = |name: &str| {
        serde_json::from_value::<hook::Input>(serde_json::json!({
            "hook_event_name": "PreToolUse",
            "cwd": "/w",
            "tool_name": name,
            "tool_input": {}
        }))
        .unwrap()
    };
    let refused =
        |input: &hook::Input| matches!(orchestrator::check(input, &ctx, WORDS), Verdict::Block(_));

    for command in [
        "ls # it's\nrm -rf x\n# '",
        "gh api -iXPOST repos/o/r/issues",
        "gh api -ifbody=1 repos/o/r/issues",
        "gh api --method=POST repos/o/r/issues",
        "overbridge gh api -X DELETE repos/o/r/labels/x",
        "overbridge gh pr merge 3",
    ] {
        assert!(refused(&bash(command).unwrap()), "{command}");
    }

    for command in [
        "ls # it's fine",
        "gh api -i repos/o/r/issues",
        "gh api -iXGET repos/o/r/issues",
        "gh api --jq .title repos/o/r/issues/1",
        "overbridge gh api repos/o/r/issues/1",
    ] {
        assert!(!refused(&bash(command).unwrap()), "{command}");
    }

    for name in [
        "mcp__s__find_and_replace",
        "mcp__s__get_or_create_page",
        "mcp__s__list_and_delete",
        "mcp__s__listAndDelete",
        "mcp__s__find_and_edit",
        "mcp__s__delete__get_x",
        "mcp__s__getaway",
        "mcp__db__query",
    ] {
        assert!(refused(&tool(name)), "{name}");
    }

    for name in [
        "mcp__s__get_issue",
        "mcp__s__listIssues",
        "mcp__s__search_code",
        "mcp__s__get_workflow_run",
        "mcp__plugin_a_b__get_doc",
        "mcp__s__get_merge_request",
        "mcp__s__list_merge_requests",
    ] {
        assert!(!refused(&tool(name)), "{name}");
    }
}

#[test]
fn a_read_only_root_config_is_never_answered_with_guard_apply() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config.yml");
    std::fs::write(&config, "guard: {}\n").unwrap();
    let mut perms = std::fs::metadata(&config).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&config, perms).unwrap();
    let ctx = ctx_of(&serde_json::json!({ "root": root.path(), "home": "/home/u" }));

    let verdict = orchestrator::check(
        &bash(&format!("rm {}", config.display())).unwrap(),
        &ctx,
        WORDS,
    );

    let Verdict::Block(reason) = verdict else {
        panic!("{verdict:?}");
    };
    assert!(
        reason.contains("source that generates the file"),
        "{reason}"
    );
    assert!(!reason.contains("guard apply"), "{reason}");
}
