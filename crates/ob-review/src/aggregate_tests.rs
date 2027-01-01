//! `review aggregate` against what the TypeScript CLI computed over the same panels: `tests/golden/review-aggregate.json`.

use std::path::{Path, PathBuf};

use pretty_assertions::assert_eq;
use serde_json::Value;

use ob_env::Env;

use super::aggregate::{Input, Output, Plan, aggregate, similar_text};
use super::aggregate_out::to_value;
use super::aggregate_run::full_of;
use super::locale;
use super::run_as;
use super::testkit::REVIEWERS;
use crate::CommentReviewer;
use ob_cmd::{Exit, Io};

fn golden() -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-aggregate.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn comments(text: &str) -> Vec<(CommentReviewer, String)> {
    REVIEWERS
        .comments
        .iter()
        .map(|one| (*one, text.to_owned()))
        .collect()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("string")
}

#[test]
fn panels_match() {
    for case in golden() {
        let input = &case["input"];
        let outputs: Vec<Output> = input["outputs"]
            .as_array()
            .expect("outputs")
            .iter()
            .map(|one| Output {
                file: text(&one["file"]).to_owned(),
                text: text(&one["text"]).to_owned(),
                mtime_ms: one["mtimeMs"].as_f64(),
            })
            .collect();
        let plan = Some(&input["plan"])
            .filter(|raw| !raw.is_null())
            .map(|raw| Plan::from_value(raw, REVIEWERS.local).expect("plan"));
        let own = input["own"].as_bool().expect("own");
        let made = aggregate(&Input {
            outputs: &outputs,
            comments: &comments(text(&input["copilot"])),
            local: REVIEWERS.local,
            plan: plan.as_ref(),
            own,
        });

        if case["unsupported"].as_bool() == Some(true) {
            assert!(made.is_err(), "{}", case["name"]);

            continue;
        }
        let made = made.expect("supported");
        let value = to_value(&made, plan.as_ref(), "/scratch/x", own);

        assert_eq!(
            value.to_string(),
            case["out"].to_string(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn a_reviewer_whose_output_did_not_parse_says_so() {
    let case = golden()
        .into_iter()
        .find(|one| one["name"] == "missing-planned")
        .expect("case");
    let plan = Plan::from_value(&case["input"]["plan"], REVIEWERS.local).expect("plan");
    let outputs = [
        Output {
            file: "ghost.json".to_owned(),
            text: "not json".to_owned(),
            mtime_ms: None,
        },
        Output {
            file: "late.json".to_owned(),
            text: r#"{"persona":"late","status":"failed","reason":"token=hunter2hunter2 rejected","findings":[]}"#.to_owned(),
            mtime_ms: None,
        },
    ];
    let made = aggregate(&Input {
        outputs: &outputs,
        comments: &comments(""),
        local: REVIEWERS.local,
        plan: Some(&plan),
        own: true,
    })
    .expect("supported");
    let value = to_value(&made, Some(&plan), "/scratch/x", true);
    let reason = value["tally"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == "ghost"))
        .map(|row| row["reason"].clone());

    assert_eq!(reason, Some(Value::from("unparsed: not valid JSON")));
    assert!(!value.to_string().contains("\"reason\":\"token=hunter2"));
}

#[test]
fn similar_summaries() {
    assert!(similar_text("Missing  AUTH check", "missing auth check"));
    assert!(similar_text(
        "authorization check missing for admin route handler",
        "Missing authorization check on the admin route handler"
    ));
    assert!(!similar_text(
        "rename variable",
        "unclear name for helper function"
    ));
    assert!(!similar_text("the and for", "this that with"));
}

#[test]
fn collation_matches_locale_compare() {
    let order = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789aAbBcCdDeEfFgGhHiIjJkKlLmMnNoOpPqQrRsStTuUvVwWxXyYzZ";
    let chars: Vec<String> = order.chars().map(String::from).collect();

    for (at, left) in chars.iter().enumerate() {
        for right in chars.iter().skip(at.saturating_add(1)) {
            assert_eq!(
                locale::compare(left, right),
                std::cmp::Ordering::Less,
                "{left:?} < {right:?}"
            );
        }
    }
    assert_eq!(locale::compare("a1", "a01"), std::cmp::Ordering::Greater);
    assert_eq!(locale::compare("ab", "Ab"), std::cmp::Ordering::Less);
    assert!(!locale::known("é"));
}

const NOW: u64 = 1_797_000_100_000;

/// A fixture folder holding the `missing-planned` panel, bound to workspace `alpha`.
fn folder(scope: bool) -> (tempfile::TempDir, Env, PathBuf) {
    let case = golden()
        .into_iter()
        .find(|one| one["name"] == "missing-planned")
        .expect("case");
    let root = tempfile::tempdir().expect("root");
    let dir = root.path().join("rev");
    let mut plan = case["input"]["plan"].clone();

    if scope {
        plan["scope"] =
            serde_json::json!({ "branch": "feat/x", "head": "abcdef0123", "tree": "tree-new" });
    }
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("plan.json"), plan.to_string()).expect("plan");

    for one in case["input"]["outputs"].as_array().expect("outputs") {
        std::fs::write(dir.join(text(&one["file"])), text(&one["text"])).expect("output");
    }
    let env = Env {
        root: root.path().to_path_buf(),
        cwd: root.path().to_path_buf(),
        name: Some("alpha".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    if scope {
        std::fs::write(root.path().join("config.yml"), "").expect("config");
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .arg(root.path())
                .status()
                .expect("git")
                .success()
        );
    }

    (root, env, dir)
}

fn aggregate_run(env: &Env, dir: &Path) -> (Exit, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_as(
        env,
        (
            ob_provider::registry![],
            REVIEWERS,
            ob_provider_github_run::FORGE,
        ),
        &["aggregate", dir.to_str().expect("path")],
        &mut Io {
            now_ms: NOW,
            out: &mut out,
            err: &mut err,
        },
        &|| false,
    );

    (exit, String::from_utf8(out).expect("utf8"))
}

fn lines(root: &Path, name: &str) -> Vec<Value> {
    std::fs::read_to_string(root.join(".overbridge").join(name))
        .unwrap_or_default()
        .lines()
        .map(|row| serde_json::from_str(row).expect("json"))
        .collect()
}

#[test]
fn a_run_saves_the_report_and_records_the_panel_once() {
    let (root, env, dir) = folder(false);
    let (exit, printed) = aggregate_run(&env, &dir);

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(
        std::fs::read_to_string(dir.join("aggregate.json")).expect("saved"),
        printed
    );

    let history = lines(root.path(), "history/alpha.jsonl");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["kind"], "review");
    assert_eq!(history[0]["run"], "mxj3ei2o-x");
    assert_eq!(
        std::fs::read_to_string(root.path().join(".overbridge/progress/alpha.json"))
            .expect("facts"),
        format!("{{\"review\":{{\"at\":{NOW},\"findings\":2}},\"v\":2}}\n")
    );
    let stored = lines(root.path(), "findings/alpha.jsonl");

    assert_eq!(stored.len(), 3);

    aggregate_run(&env, &dir);

    assert_eq!(lines(root.path(), "findings/alpha.jsonl").len(), 3);
    assert_eq!(lines(root.path(), "history/alpha.jsonl").len(), 2);
}

#[test]
fn a_repo_with_no_earlier_panel_is_recorded_here() {
    let (_root, env, dir) = folder(true);

    assert_eq!(aggregate_run(&env, &dir).0, Exit::Code(0));
}

#[test]
fn a_panel_in_a_worktree_is_counted_in_the_outcome_record() {
    let (root, mut env, dir) = folder(true);
    env.root = root.path().canonicalize().expect("root");
    env.cwd = env.root.join("alpha/app");
    std::fs::create_dir_all(&env.cwd).expect("worktree");
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&env.cwd)
            .status()
            .expect("git")
            .success()
    );

    assert_eq!(aggregate_run(&env, &dir).0, Exit::Code(0));

    let review = ob_fs::outcome::read(&env.root.join(".overbridge"), "alpha")
        .expect("read")
        .expect("record")
        .layers["app@"]
        .review
        .clone()
        .expect("review");

    assert_eq!(review.findings.len(), 3);
    assert_ne!(review.personas, Vec::<String>::new());
}

/// A repo in `root` with `src/auth.ts` committed twice, line 10 changed in between: the two trees.
fn two_trees(root: &Path) -> (String, String) {
    let git = |args: &[&str]| {
        let found = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
            .arg(root)
            .args(args)
            .output()
            .expect("git");

        assert!(found.status.success(), "{args:?}");

        String::from_utf8(found.stdout)
            .expect("utf8")
            .trim()
            .to_owned()
    };
    let numbered = |changed: bool| {
        (1..=20)
            .map(|row| {
                if changed && row == 10 {
                    "changed".to_owned()
                } else {
                    format!("line {row}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    std::fs::create_dir_all(root.join("src")).expect("src");

    let mut trees = Vec::new();

    for changed in [false, true] {
        std::fs::write(root.join("src/auth.ts"), numbered(changed)).expect("file");
        git(&["add", "src/auth.ts"]);
        git(&["commit", "-q", "-m", "x"]);
        trees.push(git(&["rev-parse", "HEAD^{tree}"]));
    }
    let mut found = trees.into_iter();

    (found.next().expect("before"), found.next().expect("after"))
}

/// The folder of a panel that ran on `after`, in a repo whose history holds an earlier own panel on `before` with these findings.
fn follow_up(findings: &Value) -> (tempfile::TempDir, Env, PathBuf) {
    let (root, env, dir) = folder(true);
    let (before, after) = two_trees(root.path());
    let mut plan: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plan.json")).expect("plan"))
            .expect("json");

    plan["scope"]["tree"] = after.into();
    std::fs::write(dir.join("plan.json"), plan.to_string()).expect("plan");

    let earlier = serde_json::json!({
        "kind": "review", "at": NOW - 1000, "own": true, "run": "old-run", "tree": before, "branch": "feat/x", "status": "ok",
        "reviewers": [{ "name": "security", "findings": findings }],
    });

    std::fs::create_dir_all(root.path().join(".overbridge/history")).expect("dir");
    std::fs::write(
        root.path().join(".overbridge/history/alpha.jsonl"),
        format!("{earlier}\n"),
    )
    .expect("history");

    (root, env, dir)
}

#[test]
fn a_panel_settles_the_change_requests_of_the_one_before() {
    let (root, env, dir) = follow_up(&serde_json::json!([
        { "id": "near", "severity": "change-requested", "file": "src/auth.ts", "line": 11, "outcome": "open" },
        { "id": "far", "severity": "change-requested", "file": "src/auth.ts", "line": 18, "outcome": "open" },
        { "id": "nit", "severity": "nit", "file": "src/auth.ts", "line": 10, "outcome": "open" },
    ]));

    assert_eq!(aggregate_run(&env, &dir).0, Exit::Code(0));

    let history = lines(root.path(), "history/alpha.jsonl");

    assert_eq!(history.len(), 3);
    assert_eq!(
        history[1],
        serde_json::json!({
            "kind": "review-outcome", "at": NOW, "run": "old-run", "inferred": true,
            "outcomes": [{ "id": "near", "outcome": "fixed" }, { "id": "far", "outcome": "skipped" }],
        })
    );
    assert_eq!(history[2]["kind"], "review");
    assert_eq!(
        lines(root.path(), "findings/alpha.jsonl")
            .iter()
            .filter(|row| row["kind"] == "disposition")
            .collect::<Vec<_>>(),
        vec![&serde_json::json!({
            "kind": "disposition", "at": NOW, "ws": "alpha", "id": "near", "outcome": "actioned",
            "note": "inferred: its lines changed before the next panel on this branch", "by": "review-inferred",
        })]
    );
}

#[test]
fn a_change_request_the_new_panel_still_reports_stays_undecided() {
    let (root, env, dir) = follow_up(&serde_json::json!([
        { "id": "worded-differently", "severity": "change-requested", "file": "src/auth.ts", "line": 10, "outcome": "open" },
    ]));

    assert_eq!(aggregate_run(&env, &dir).0, Exit::Code(0));
    assert_eq!(lines(root.path(), "history/alpha.jsonl").len(), 2);
}

#[test]
fn an_unwritable_findings_store_leaves_the_earlier_panel_undecided() {
    let (root, env, dir) = follow_up(&serde_json::json!([
        { "id": "near", "severity": "change-requested", "file": "src/auth.ts", "line": 11, "outcome": "open" },
    ]));

    std::fs::write(root.path().join(".overbridge/findings"), "not a folder").expect("blocker");

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_as(
        &env,
        (
            ob_provider::registry![],
            REVIEWERS,
            ob_provider_github_run::FORGE,
        ),
        &["aggregate", dir.to_str().expect("path")],
        &mut Io {
            now_ms: NOW,
            out: &mut out,
            err: &mut err,
        },
        &|| false,
    );

    assert_eq!(exit, Exit::Code(0));
    assert!(String::from_utf8(err).expect("utf8").contains(
        "could not infer the previous panel's outcomes (the findings store cannot be written)"
    ));
    assert_eq!(
        lines(root.path(), "history/alpha.jsonl")
            .iter()
            .map(|row| row["kind"].clone())
            .collect::<Vec<_>>(),
        vec![serde_json::json!("review"), serde_json::json!("review")]
    );
}

#[test]
fn a_dropped_duplicate_leaves_its_proof_with_the_finding_kept() {
    let output = |persona: &str, extra: &str| Output {
        file: format!("{persona}.json"),
        text: format!(
            r#"{{"persona":"{persona}","findings":[{{"severity":"change-requested","category":"failure-paths","file":"a.rs","line":3,"summary":"The empty name is dropped on save","detail":"d"{extra}}}]}}"#
        ),
        mtime_ms: None,
    };
    let proved = r#","bug":true,"proof":"Save an empty name; nothing is saved""#;

    let other = Output {
        file: "code-review.json".to_owned(),
        text: r#"{"persona":"code-review","findings":[{"severity":"change-requested","category":"correctness","file":"a.rs","line":4,"summary":"Retry ignores status","detail":"d","proof":"Get a 500"}]}"#.to_owned(),
        mtime_ms: None,
    };

    for (outputs, proof, unproven) in [
        (
            vec![output("security", ""), other],
            Value::Null,
            serde_json::json!(true),
        ),
        (
            vec![output("security", ""), output("code-review", proved)],
            serde_json::json!("Save an empty name; nothing is saved"),
            Value::Null,
        ),
        (
            vec![output("security", "")],
            Value::Null,
            serde_json::json!(true),
        ),
    ] {
        let made = aggregate(&Input {
            outputs: &outputs,
            comments: &comments(""),
            local: REVIEWERS.local,
            plan: None,
            own: true,
        })
        .expect("supported");
        let value = to_value(&made, None, "/scratch/x", true);

        assert_eq!(value["findings"].as_array().map(Vec::len), Some(1));
        assert_eq!(value["findings"][0]["proof"], proof);
        assert_eq!(value["findings"][0]["unproven"], unproven);

        let id = value["findings"][0]["id"].as_str().expect("id");
        let full = full_of(&made)("security", "change-requested", "a.rs", 3, id).expect("stored");
        assert_eq!(full.proof, proof.as_str().unwrap_or_default());
    }
}
