//! The history, findings and fact writers against what the TypeScript CLI produced: `tests/golden/review-writers.json`.

use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::writers::{
    Found, Full, PanelMeta, RecordMeta, append_findings, finding_id, finding_record, panel_records,
    panel_status, redact_summary, review_record, run_id, stamp_fixes,
};
use super::{facts, writers};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-writers.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().expect("array")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("string")
}

#[test]
fn summaries_match() {
    for case in list(&golden(), "summaries") {
        assert_eq!(redact_summary(text(&case["in"])), text(&case["out"]));
    }
}

#[test]
fn ids_match() {
    for case in list(&golden(), "ids") {
        let args = case["args"].as_array().expect("args");

        assert_eq!(
            finding_id(
                text(&args[0]),
                text(&args[1]),
                text(&args[2]),
                args[3].as_i64().expect("line"),
                text(&args[4]),
            ),
            text(&case["out"])
        );
    }
}

#[test]
fn another_issue_at_the_same_spot_has_its_own_id() {
    let id = |summary: &str| finding_id("security", "nit", "a.rs", 3, summary);

    assert_eq!(id("Token is not checked."), id("token is not checked"));
    assert_ne!(id("token is not checked"), id("token is logged"));
}

#[test]
fn run_ids_match() {
    for case in list(&golden(), "runs") {
        let args = case["args"].as_array().expect("args");

        assert_eq!(
            run_id(
                args[0].as_u64().expect("at"),
                args[1].as_str(),
                args[2].as_str()
            ),
            Some(text(&case["out"]).to_owned())
        );
    }
}

#[test]
fn statuses_match() {
    for case in list(&golden(), "statuses") {
        let tally = case["tally"].as_array().expect("tally");

        assert_eq!(panel_status(tally), text(&case["out"]));
    }
}

#[test]
fn records_match() {
    for case in list(&golden(), "records") {
        let meta = &case["meta"];
        let made = review_record(
            Some(&case["plan"]).filter(|plan| !plan.is_null()),
            case["tally"].as_array().expect("tally"),
            &RecordMeta {
                own: meta["own"].as_bool().expect("own"),
                at: meta["at"].as_u64().expect("at"),
                repo: meta["repo"].as_str(),
                status: meta["status"].as_str(),
            },
        );

        assert_eq!(made.to_string(), case["out"].to_string());
        assert_eq!(
            writers::findings_to_fix(&made),
            case["fix"].as_u64().expect("fix")
        );
    }
}

#[test]
fn finding_records_match() {
    for case in list(&golden(), "findingRecs") {
        let args = case["args"].as_array().expect("args");

        assert_eq!(
            finding_record(
                &Found {
                    persona: text(&args[0]),
                    severity: text(&args[1]),
                    category: text(&args[2]),
                    file: text(&args[3]),
                    line: args[4].as_i64().expect("line"),
                    summary: text(&args[5]),
                },
                text(&args[6])
            ),
            case["out"]
        );
    }
}

#[test]
fn panels_match() {
    let golden = golden();
    let wholes = list(&golden, "full");
    let find = |reviewer: &str, severity: &str, file: &str, line: i64, _: &str| {
        wholes
            .iter()
            .find(|one| {
                one["reviewer"] == reviewer
                    && one["severity"] == severity
                    && one["file"] == file
                    && one["line"] == line
            })
            .map(|one| Full {
                summary: text(&one["summary"]),
                detail: text(&one["detail"]),
                suggestion: text(&one["suggestion"]),
                bug: one["bug"].as_bool(),
                proof: one["proof"].as_str().unwrap_or_default(),
            })
    };

    for case in list(&golden, "panels") {
        let meta = &case["meta"];
        let made = panel_records(
            list(&golden, "tally"),
            &find,
            &PanelMeta {
                reviewers: crate::testkit::REVIEWERS,
                ws: text(&meta["ws"]),
                repo: meta["repo"].as_str(),
                pr: meta["pr"].as_u64(),
                branch: meta["branch"].as_str(),
                run: meta["run"].as_str(),
                sha: meta["sha"].as_str(),
            },
            case["now"].as_u64().expect("now"),
        );

        assert_eq!(Value::Array(made), case["out"]);
    }
}

#[test]
fn stored_findings_are_not_stored_twice() {
    let dir = tempfile::tempdir().expect("dir");
    let one = json!({ "kind": "finding", "id": "aa", "at": 1 });
    let note = json!({ "kind": "disposition", "id": "aa", "at": 1 });

    assert!(append_findings(
        dir.path(),
        "w",
        vec![one.clone(), note.clone()]
    ));
    assert!(append_findings(dir.path(), "w", vec![one, note]));

    let rows = std::fs::read_to_string(dir.path().join("findings/w.jsonl")).expect("file");

    assert_eq!(rows.lines().count(), 3);
}

#[test]
fn a_run_suffix_cut_inside_a_surrogate_pair_is_not_made() {
    assert_eq!(run_id(36, Some("abcdef😀"), None), None);
    assert_eq!(
        run_id(36, Some("😀abcdefg"), None),
        Some("10-😀abcde".to_owned())
    );
    assert_eq!(
        run_id(36, Some("abcdefgh"), None),
        Some("10-abcdefg".to_owned())
    );
}

#[test]
fn a_torn_line_does_not_hide_the_stored_findings() {
    let dir = tempfile::tempdir().expect("dir");
    let one = json!({ "kind": "finding", "id": "aa", "at": 1 });
    let path = dir.path().join("findings/w.jsonl");

    std::fs::create_dir_all(dir.path().join("findings")).expect("dir");
    std::fs::write(
        &path,
        [one.to_string().as_bytes(), b"\n{\"id\":\"\xF0\x9F"].concat(),
    )
    .expect("file");

    assert!(append_findings(dir.path(), "w", vec![one]));
    assert_eq!(
        std::fs::read(&path)
            .expect("file")
            .split(|byte| *byte == b'\n')
            .count(),
        2
    );
}

#[test]
fn review_fact_keeps_the_marked_time() {
    let dir = tempfile::tempdir().expect("dir");

    let file = facts::path(dir.path(), "w");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(&file, r#"{"v":2,"steps":{"proposedAt":1}}"#).expect("seed");

    assert!(facts::record_marked(dir.path(), "w", 5));
    assert!(facts::record_review(dir.path(), "w", 3, 9));

    let raw = std::fs::read_to_string(facts::path(dir.path(), "w")).expect("file");

    assert_eq!(
        serde_json::from_str::<Value>(&raw).expect("json"),
        json!({
            "v": 2,
            "markedAt": 5,
            "review": { "at": 9, "findings": 3 },
            "steps": { "proposedAt": 1 }
        })
    );
}

#[test]
fn a_fix_is_stamped_only_for_the_runs_ids_once_head_has_moved() {
    let dir = tempfile::tempdir().expect("dir");
    let fixed = |id: &str, by: &str| json!({ "kind": "disposition", "at": 2, "id": id, "outcome": "actioned", "by": by });
    let ids = ["a", "c"].into();

    assert!(append_findings(
        dir.path(),
        "w",
        vec![
            fixed("a", "review-outcome"),
            fixed("b", "review-outcome"),
            fixed("c", "agent"),
        ],
    ));
    assert!(stamp_fixes(
        dir.path(),
        "w",
        &ids,
        ("aaaaaaa", "aaaaaaa"),
        3
    ));
    assert!(stamp_fixes(
        dir.path(),
        "w",
        &ids,
        ("aaaaaaa", "bbbbbbb"),
        4
    ));

    let text = std::fs::read_to_string(dir.path().join("findings/w.jsonl")).expect("store");
    let stamped: Vec<Value> = text
        .lines()
        .skip(3)
        .map(|line| serde_json::from_str(line).expect("line"))
        .collect();

    assert_eq!(
        stamped,
        vec![
            json!({ "kind": "disposition", "at": 4, "id": "a", "outcome": "actioned", "by": "review-outcome", "fixSha": "bbbbbbb" })
        ]
    );
}
