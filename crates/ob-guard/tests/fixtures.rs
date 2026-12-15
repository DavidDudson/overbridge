//! Every case in `proto/fixtures/guard` (recorded from the TypeScript `check`) gets the same verdict from the Rust rules, Bash included.
//! A call whose verdict needs the native-tools table or the per-item `gh` read record is deferred, and only those.

use ob_guard::config::Deny;
use ob_guard::{Ctx, NativeMode, Verdict, check};
use ob_proto::hook::HookInput;
use ob_testkit::{fixture, read_json};
use serde_json::Value;

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map_or_else(Vec::new, |l| {
        l.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn ctx_of(c: &Value) -> Ctx {
    let text = |k: &str| {
        c.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let extra = c.get("extra");
    let deny = extra
        .and_then(|e| e.get("deny"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |l| {
            l.iter()
                .map(|d| Deny {
                    regex: text_of(d, "regex"),
                    flags: text_of(d, "flags"),
                    reason: text_of(d, "reason"),
                })
                .collect()
        });
    let native = match c
        .get("native")
        .and_then(|n| n.get("mode"))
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
        read_paths: strings(extra.and_then(|e| e.get("readPaths"))),
        read_root_config: extra
            .and_then(|e| e.get("readRootConfig"))
            .and_then(Value::as_bool),
        review: c.get("review").and_then(Value::as_bool).unwrap_or(false),
        deny,
        require_check: strings(extra.and_then(|e| e.get("requireCheck"))),
        require_check_scripts: strings(extra.and_then(|e| e.get("requireCheckScripts"))),
        check_wake: c.get("checkWake").and_then(Value::as_bool).unwrap_or(false),
        repos: c.get("repos").map(|r| strings(Some(r))),
        native,
        gh_nudge: c.get("ghNudge").and_then(Value::as_bool).unwrap_or(false),
    }
}

fn text_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn replays_the_typescript_verdicts() {
    let mut judged = 0;
    let mut deferred = Vec::new();
    let mut wrong = Vec::new();

    for entry in std::fs::read_dir(fixture("guard")).unwrap() {
        let case = read_json(&entry.unwrap().path()).unwrap();
        let name = case["name"].as_str().unwrap_or_default().to_owned();
        let input: HookInput = serde_json::from_value(case["input"].clone()).unwrap();
        let got = check(&input, &ctx_of(&case["ctx"]));

        if matches!(got, Verdict::Deferred(_)) {
            let native = case["ctx"]["native"]["mode"].as_str();
            let known = matches!(native, Some("nudge" | "ban"));

            assert!(known, "{name}: deferred with no native-tools mode");
            deferred.push(name);
            continue;
        }

        let want = match case["expect"]["verdict"].as_str() {
            Some("allow" | "nudge") => Verdict::Allow,
            Some("block") => Verdict::Block(case["expect"]["reason"].as_str().unwrap().to_owned()),
            other => panic!("{name}: unexpected verdict {other:?} for a call Rust judged"),
        };

        judged += 1;

        if got != want {
            wrong.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }

    assert!(judged >= 100, "judged {judged} cases");
    assert!(
        wrong.is_empty(),
        "{} of {judged} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(
        deferred.len() >= 5,
        "only {} cases deferred",
        deferred.len()
    );
}
