//! Every case in `proto/fixtures/orchestrator/cases.json` (recorded from the TypeScript `checkOrchestrator`) gets the same verdict from the Rust port.

use ob_guard::orchestrator::{OrchCtx, check_orchestrator};
use ob_guard::{NativeMode, Verdict};
use ob_proto::hook::HookInput;
use ob_testkit::{fixture, read_json};
use serde_json::Value;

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
        let input: HookInput = serde_json::from_value(case["input"].clone()).unwrap();
        let want = match case["expect"]["verdict"].as_str() {
            Some("allow") => Verdict::Allow,
            Some("nudge") => {
                Verdict::Advice(case["expect"]["context"].as_str().unwrap().to_owned())
            }
            Some("block") => Verdict::Block(case["expect"]["reason"].as_str().unwrap().to_owned()),
            other => panic!("{name}: unexpected verdict {other:?}"),
        };
        let got = check_orchestrator(&input, &ctx_of(&case["ctx"]));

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

fn bash(command: &str) -> Result<HookInput, serde_json::Error> {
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
        check_orchestrator(&bash("overbridge pr checks --pr 7").unwrap(), &ctx),
        Verdict::Allow
    );

    for blocked in ["overbridge pr reply T1", "overbridge pr-checks"] {
        assert!(
            matches!(
                check_orchestrator(&bash(blocked).unwrap(), &ctx),
                Verdict::Block(_)
            ),
            "{blocked} should be blocked"
        );
    }
}
