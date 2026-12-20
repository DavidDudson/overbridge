//! Verdicts recorded from the TypeScript policy (deleted; the goldens keep its verdicts) over argvs, paths and symlinks.

use std::collections::BTreeMap;

use ob_request_policy::{PolicyCtx, Verdict, argv_problem, classify, program_verdict};
use pretty_assertions::assert_eq;
use serde_json::Value;

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().map_or_default(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    })
}

fn verdict(value: &Value) -> Verdict {
    let reason = text(value, "reason");

    match text(value, "kind").as_str() {
        "ok" => Verdict::Ok,
        "manual" => Verdict::Manual(reason),
        _ => Verdict::Deny(reason),
    }
}

#[test]
fn verdicts_match_the_typescript_policy() {
    let raw = include_str!("golden.json");
    let parsed: Result<Value, _> = serde_json::from_str(raw);
    assert!(parsed.is_ok(), "golden.json parses");
    let cases = parsed.unwrap_or_default();
    let list = cases.as_array().cloned().unwrap_or_default();
    assert!(list.len() > 250, "the golden holds the recorded cases");

    for case in &list {
        let argv = strings(case.get("argv").unwrap_or(&Value::Null));
        let ctx = case.get("ctx").unwrap_or(&Value::Null);
        let links: BTreeMap<String, String> = case
            .get("links")
            .and_then(Value::as_object)
            .map_or_default(|map| {
                map.iter()
                    .map(|(from, to)| (from.clone(), to.as_str().unwrap_or_default().to_owned()))
                    .collect()
            });
        let real = |path: &str| links.get(path).cloned().unwrap_or_else(|| path.to_owned());
        let home = text(ctx, "home");
        let root = text(ctx, "root");
        let meta = text(ctx, "meta");
        let ws_dir = text(ctx, "wsDir");
        let tmp = text(ctx, "tmp");
        let cwd = text(ctx, "cwd");
        let resolved = case.get("resolved").and_then(Value::as_str);
        let policy = PolicyCtx {
            home: &home,
            root: &root,
            meta: &meta,
            ws_dir: &ws_dir,
            tmp: &tmp,
            cwd: &cwd,
            real: &real,
            resolved,
        };
        let label: String = argv.join(" ").chars().take(80).collect();

        assert_eq!(
            argv_problem(&argv),
            case.get("problem")
                .and_then(Value::as_str)
                .map(str::to_owned),
            "problem of {label}"
        );
        assert_eq!(
            program_verdict(&argv),
            verdict(case.get("program").unwrap_or(&Value::Null)),
            "program verdict of {label}"
        );
        assert_eq!(
            classify(&argv, &policy),
            verdict(case.get("verdict").unwrap_or(&Value::Null)),
            "verdict of {label} (resolved {resolved:?})"
        );
    }
}
