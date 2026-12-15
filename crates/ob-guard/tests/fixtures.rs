//! Every non-Bash call in `proto/fixtures/guard` (recorded from the TypeScript `check`) gets the same verdict from the Rust rules.

use ob_guard::{Ctx, Verdict, check};
use ob_proto::hook::HookInput;
use ob_testkit::{fixture, read_json};
use serde_json::Value;

fn ctx_of(c: &Value) -> Ctx {
    let text = |k: &str| {
        c.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let extra = c.get("extra");
    let read_paths = extra
        .and_then(|e| e.get("readPaths"))
        .and_then(Value::as_array)
        .map_or_default(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });

    Ctx {
        root: text("root").into(),
        ws: text("ws"),
        home: text("home").into(),
        read_paths,
        read_root_config: extra
            .and_then(|e| e.get("readRootConfig"))
            .and_then(Value::as_bool),
        review: c.get("review").and_then(Value::as_bool).unwrap_or(false),
    }
}

#[test]
fn replays_the_typescript_verdicts() {
    let mut judged = 0;
    let mut wrong = Vec::new();

    for entry in std::fs::read_dir(fixture("guard")).unwrap() {
        let case = read_json(&entry.unwrap().path()).unwrap();
        let input: HookInput = serde_json::from_value(case["input"].clone()).unwrap();

        if input.tool_name.as_deref() == Some("Bash") {
            continue;
        }

        let want = match case["expect"]["verdict"].as_str() {
            Some("allow") => Verdict::Allow,
            Some("block") => Verdict::Block(case["expect"]["reason"].as_str().unwrap().to_owned()),
            other => panic!("{}: unexpected verdict {other:?}", case["name"]),
        };
        let got = check(&input, &ctx_of(&case["ctx"]));

        judged += 1;

        if got != want {
            wrong.push(format!("{}: want {want:?}, got {got:?}", case["name"]));
        }
    }

    assert!(judged >= 30, "judged {judged} non-Bash cases");
    assert!(
        wrong.is_empty(),
        "{} of {judged} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
