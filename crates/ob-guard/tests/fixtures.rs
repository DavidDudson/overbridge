//! Every case in `proto/fixtures/guard` (recorded from the TypeScript `check`) gets the same verdict from the Rust rules, Bash included:
//! the block reason or the advice text, and for a per-item `gh` read the record the call leaves in the nudge store.

use std::path::Path;

use ob_guard::config::Deny;
use ob_guard::gh_nudge::Nudge;
use ob_guard::{Agent, Ctx, GhNudge, NativeMode, Setting, Verdict, check};
use ob_proto::hook;
use ob_testkit::{fixture, read_json};
use serde_json::Value;

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

fn ctx_of(ctx_json: &Value, store_dir: &Path) -> Ctx {
    let text = |key: &str| {
        ctx_json
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let extra = ctx_json.get("extra");
    let deny = extra
        .and_then(|err| err.get("deny"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter()
                .map(|dep| Deny {
                    regex: text_of(dep, "regex"),
                    flags: text_of(dep, "flags"),
                    reason: text_of(dep, "reason"),
                })
                .collect()
        });
    let native = match ctx_json
        .get("native")
        .and_then(|name| name.get("mode"))
        .and_then(Value::as_str)
    {
        Some("nudge") => NativeMode::Nudge,
        Some("ban") => NativeMode::Ban,
        _ => NativeMode::Off,
    };

    Ctx {
        root: text("root").into(),
        ws: text("ws"),
        home: text("home").into(),
        read_paths: strings(extra.and_then(|err| err.get("readPaths"))),
        read_root_config: extra
            .and_then(|err| err.get("readRootConfig"))
            .and_then(Value::as_bool),
        setting: Setting::from(
            ctx_json
                .get("review")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        deny,
        require_check: strings(extra.and_then(|err| err.get("requireCheck"))),
        require_check_scripts: strings(extra.and_then(|err| err.get("requireCheckScripts"))),
        check_wake: ctx_json
            .get("checkWake")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        repos: ctx_json.get("repos").map(|rule| strings(Some(rule))),
        native,
        native_allow: strings(ctx_json.get("native").and_then(|name| name.get("allow"))),
        native_loaded: ctx_json
            .get("native")
            .and_then(|name| name.get("loaded"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        gh_nudge: ctx_json.get("ghNudge").map_or(GhNudge::Off, |nudge| {
            GhNudge::Record(Nudge {
                dir: store_dir.to_path_buf(),
                window_ms: nudge
                    .get("windowMs")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                now_ms: nudge.get("now").and_then(Value::as_u64).unwrap_or_default(),
            })
        }),
        ship_ask: ctx_json
            .get("shipAsk")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        browser_mcp: extra
            .and_then(|err| err.get("browserMcp"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .into(),
        agent: if ctx_json.get("agent").and_then(Value::as_str) == Some("agy") {
            Agent::Agy
        } else {
            Agent::Claude
        },
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The verdict a case expects, or why the case is malformed.
fn expected_verdict(case: &Value, name: &str) -> Result<Verdict, String> {
    let expect = case.get("expect");
    let text = |key: &str| {
        expect
            .and_then(|found| found.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{name}: expect.{key} is not a string"))
    };

    match expect
        .and_then(|found| found.get("verdict"))
        .and_then(Value::as_str)
    {
        Some("allow") => Ok(Verdict::Allow),
        Some("nudge") => text("context").map(Verdict::Advice),
        Some("block") => text("reason").map(Verdict::Block),
        other => Err(format!("{name}: unexpected verdict {other:?}")),
    }
}

/// How the gh-read record in `file` differs from what the case expects, or `None`. `seeded` is what the record held before the call.
fn store_mismatch(case: &Value, file: &Path, seeded: Option<&str>, name: &str) -> Option<String> {
    let after = std::fs::read_to_string(file).ok();
    let have: Option<Value> = after
        .as_deref()
        .map(|tail| serde_json::from_str(tail).unwrap_or(Value::Null));
    let want_store = match case.get("store") {
        None | Some(Value::Null) => {
            seeded.map(|tail| serde_json::from_str(tail).unwrap_or(Value::Null))
        }
        Some(value) => Some(value.clone()),
    };

    (have != want_store).then(|| format!("{name}: store want {want_store:?}, got {have:?}"))
}

#[test]
fn replays_the_typescript_verdicts() {
    let mut judged = 0;
    let mut stored = 0;
    let mut wrong = Vec::new();

    for entry in std::fs::read_dir(fixture("guard")).unwrap() {
        let case = read_json(&entry.unwrap().path()).unwrap();
        let name = case["name"].as_str().unwrap_or_default().to_owned();
        let input: hook::Input = serde_json::from_value(case["input"].clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ws1.json");
        let seeded = case["ctx"]["ghNudge"].get("store").map(Value::to_string);

        if let Some(text) = &seeded {
            std::fs::write(&file, text).unwrap();
        }

        let got = check(&input, &ctx_of(&case["ctx"], dir.path()));
        let want = expected_verdict(&case, &name);

        judged += 1;

        match want {
            Ok(want) if got == want => {}
            Ok(want) => wrong.push(format!("{name}: want {want:?}, got {got:?}")),
            Err(problem) => wrong.push(problem),
        }

        if case.get("store").is_some() {
            stored += 1;
            wrong.extend(store_mismatch(&case, &file, seeded.as_deref(), &name));
        }
    }

    assert!(judged >= 100, "judged {judged} cases");
    assert!(stored >= 10, "only {stored} cases check the gh-read record");
    assert!(
        wrong.is_empty(),
        "{} of {judged} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
