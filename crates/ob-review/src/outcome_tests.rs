//! `review outcome` against `tests/golden/review-outcome.json`. A case recorded with no `code` is a failure: `Exit::Code(1)`, nothing written.

use std::path::Path;

use ob_env::Env;
use ob_fs::outcome::Disposition;
use pretty_assertions::assert_eq;
use serde_json::Value;

use super::outcome::fix_notes;
use super::run_as;
use ob_cmd::{Exit, Io};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-outcome.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect("text")
}

fn read(root: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(root.join(".overbridge").join(name)).ok()
}

#[test]
fn outcomes_write_what_typescript_wrote() {
    let golden = golden();

    for case in golden["cases"].as_array().expect("cases") {
        let root = tempfile::tempdir().expect("root");
        let (rev, cwd) = (root.path().join("rev"), root.path().join("cwd"));

        for dir in [&rev, &cwd, &root.path().join(".overbridge/progress")] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        std::fs::write(rev.join("plan.json"), text(&golden, "plan")).expect("plan");
        std::fs::write(rev.join("aggregate.json"), text(&golden, "aggregate")).expect("aggregate");
        std::fs::write(
            root.path().join(".overbridge/progress/alpha.json"),
            text(&golden, "progress"),
        )
        .expect("facts");

        let env = Env {
            root: root.path().to_path_buf(),
            cwd,
            name: Some("alpha".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let mut args = vec!["outcome", rev.to_str().expect("path")];
        args.extend(
            case["args"]
                .as_array()
                .expect("args")
                .iter()
                .map(|word| word.as_str().expect("word")),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_as(
            &env,
            (
                ob_provider::registry![],
                crate::testkit::REVIEWERS,
                ob_provider_github_run::FORGE,
            ),
            &args,
            &mut Io {
                now_ms: golden["now"].as_u64().expect("now"),
                out: &mut out,
                err: &mut err,
            },
            &|| false,
        );
        let wanted = |key: &str| case[key].as_str().map(str::to_owned);

        assert_eq!(
            read(root.path(), "history/alpha.jsonl"),
            wanted("history"),
            "{args:?}"
        );
        assert_eq!(
            read(root.path(), "findings/alpha.jsonl"),
            wanted("findings"),
            "{args:?}"
        );
        assert_eq!(
            read(root.path(), "progress/alpha.json"),
            wanted("progress"),
            "{args:?}"
        );

        if case["code"].is_null() {
            assert_eq!(exit, Exit::Code(1), "{args:?}");
        } else {
            assert_eq!(exit, Exit::Code(0), "{args:?}");
            assert_eq!(
                String::from_utf8(out).expect("utf8"),
                format!("{}\n", text(case, "out")),
                "{args:?}"
            );
        }
    }
}

#[test]
fn each_fixed_finding_takes_its_own_note() {
    let table = [
        (None, false, Ok(vec![])),
        (None, true, Err("a")),
        (
            Some(r#"{"a":"checks the  id first"}"#),
            true,
            Ok(vec!["checks the id first"]),
        ),
        (Some(r#"{"a":"short"}"#), false, Err("at least 8")),
        (
            Some(r#"{"b":"checks the id first"}"#),
            false,
            Err("not in --fixed"),
        ),
        (Some("nonsense"), false, Err("JSON object")),
    ];

    for (given, every, want) in table {
        match (fix_notes(given, &["a"], every), want) {
            (Ok(notes), Ok(want)) => {
                assert_eq!(notes.into_values().collect::<Vec<_>>(), want, "{given:?}");
            }
            (Err(why), Err(part)) => assert!(why.contains(part), "{given:?}: {why}"),
            (got, want) => panic!("{given:?}: {got:?} is not {want:?}"),
        }
    }
}

#[test]
fn a_skipped_default_keeps_a_reason_and_replaces_a_backed_out_fix() {
    let golden = golden();
    let root = tempfile::tempdir().expect("root");
    let (rev, findings) = (
        root.path().join("rev"),
        root.path().join(".overbridge/findings"),
    );

    for dir in [&rev, &findings] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(rev.join("plan.json"), text(&golden, "plan")).expect("plan");
    std::fs::write(rev.join("aggregate.json"), text(&golden, "aggregate")).expect("aggregate");
    std::fs::write(
        findings.join("alpha.jsonl"),
        concat!(
            r#"{"kind":"disposition","at":1,"ws":"alpha","id":"a","outcome":"actioned"}"#,
            "\n",
            r#"{"kind":"disposition","at":1,"ws":"alpha","id":"c","outcome":"not-actioned","reason":"duplicate"}"#,
            "\n",
        ),
    )
    .expect("findings");

    let meta = root.path().join(".overbridge");
    ob_fs::outcome::update(&meta, "alpha", "app", 1, |layer| {
        layer.review.get_or_insert_default().add(
            [],
            ["a", "b"].map(|id| ob_fs::outcome::Finding {
                id: id.to_owned(),
                severity: "nit".to_owned(),
                disposition: Disposition::Open,
                reason: None,
                summary: None,
                location: None,
                at: None,
                by: None,
            }),
        );
    })
    .expect("record");

    let env = Env {
        root: root.path().to_path_buf(),
        cwd: root.path().to_path_buf(),
        name: Some("alpha".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_as(
        &env,
        crate::testkit::ports(),
        &[
            "outcome",
            rev.to_str().expect("path"),
            "--fixed",
            "b",
            "--skipped",
            "a,b,c",
        ],
        &mut Io {
            now_ms: 2,
            out: &mut out,
            err: &mut err,
        },
        &|| false,
    );
    let written: Vec<Value> = read(root.path(), "findings/alpha.jsonl")
        .expect("findings")
        .lines()
        .skip(2)
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();

    let became: Vec<_> = ob_fs::outcome::read(&meta, "alpha")
        .expect("read")
        .expect("record")
        .layers
        .into_values()
        .filter_map(|layer| layer.review)
        .flat_map(|review| review.findings)
        .map(|finding| (finding.id, finding.disposition))
        .collect();

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(
        became,
        [
            ("a".to_owned(), Disposition::Open),
            ("b".to_owned(), Disposition::Fixed),
        ]
    );
    assert_eq!(
        written,
        [
            serde_json::json!({
                "kind": "disposition", "at": 2, "ws": "alpha", "id": "b", "outcome": "actioned",
                "note": "fixed in the mob-review apply step", "by": "review-outcome",
            }),
            serde_json::json!({
            "kind": "disposition", "at": 2, "ws": "alpha", "id": "a", "outcome": "not-actioned",
            "reason": "left-unfixed", "note": "left unfixed in the mob-review apply step", "by": "review-outcome",
            })
        ]
    );
}

#[test]
fn a_decision_the_user_made_is_never_replaced() {
    let golden = golden();
    let root = tempfile::tempdir().expect("root");
    let (rev, findings) = (
        root.path().join("rev"),
        root.path().join(".overbridge/findings"),
    );

    for dir in [&rev, &findings] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    std::fs::write(rev.join("plan.json"), text(&golden, "plan")).expect("plan");
    std::fs::write(rev.join("aggregate.json"), text(&golden, "aggregate")).expect("aggregate");
    let stored = concat!(
        r#"{"kind":"disposition","at":1,"ws":"alpha","id":"a","outcome":"not-actioned","by":"user"}"#,
        "\n",
        r#"{"kind":"disposition","at":1,"ws":"alpha","id":"b","outcome":"actioned","by":"user"}"#,
        "\n",
        r#"{"kind":"disposition","at":0,"ws":"alpha","id":"b","outcome":"actioned","by":"review-outcome"}"#,
        "\n",
    );
    std::fs::write(findings.join("alpha.jsonl"), stored).expect("findings");

    let env = Env {
        root: root.path().to_path_buf(),
        cwd: root.path().to_path_buf(),
        name: Some("alpha".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_as(
        &env,
        (
            ob_provider::registry![],
            crate::testkit::REVIEWERS,
            ob_provider_github_run::FORGE,
        ),
        &[
            "outcome",
            rev.to_str().expect("path"),
            "--fixed",
            "a",
            "--skipped",
            "b",
        ],
        &mut Io {
            now_ms: 2,
            out: &mut out,
            err: &mut err,
        },
        &|| false,
    );

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(
        read(root.path(), "findings/alpha.jsonl").as_deref(),
        Some(stored)
    );
}

#[test]
fn a_report_reads_the_newest_decision_made_since_it_was_written() {
    let root = tempfile::tempdir().expect("root");
    let store = root.path().join("findings");
    std::fs::create_dir_all(&store).expect("dir");
    let line = |id: &str, at: u64, outcome: &str| {
        format!(r#"{{"kind":"disposition","at":{at},"id":"{id}","outcome":"{outcome}"}}"#)
    };
    let lines = [
        line("old", 5, "actioned"),
        line("a", 20, "not-actioned"),
        line("a", 30, "actioned"),
        line("b", 20, "not-actioned"),
        line("next", 40, "actioned"),
    ];
    std::fs::write(store.join("alpha.jsonl"), lines.join("\n")).expect("store");

    let decided: Vec<(String, bool)> = ob_findings::decided(root.path(), "alpha", 10.0..40.0)
        .into_iter()
        .collect();

    assert_eq!(decided, [("a".to_owned(), true), ("b".to_owned(), false)]);
}
