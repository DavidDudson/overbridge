//! `check --changed` with the Nx planner over the engine's frozen cases in `tests/changed/cases.json`.

use rstest::rstest;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use ob_check::changed::lint::LintGroup;
use ob_check::changed::summary::{
    Cache, Failure, Outcome, Row, SummaryInput, build_summary, failures_by_file,
};
use ob_check::changed::{ChangedLint, ChangedPlan, Deps, StepKind, StepResult, check_changed};

use super::{PLANNER, nx_rerun, nx_step, parse_nx_run, parse_project_list, runs_eslint};

const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Why a recorded case cannot be read.
#[derive(Debug, thiserror::Error)]
enum CaseError {
    #[error("no {key} in {value}")]
    Missing { key: String, value: String },
    #[error("{0} is not an outcome")]
    Outcome(String),
    #[error(transparent)]
    Read(#[from] std::io::Error),
    #[error(transparent)]
    Parse(#[from] serde_json::Error),
}

fn cases() -> Result<Value, CaseError> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-check/tests/changed/cases.json");

    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

fn field<'doc>(value: &'doc Value, key: &str) -> Result<&'doc Value, CaseError> {
    value.get(key).ok_or_else(|| CaseError::Missing {
        key: key.to_owned(),
        value: value.to_string(),
    })
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn outcome(word: &str) -> Result<Outcome, CaseError> {
    match word {
        "pass" => Ok(Outcome::Pass),
        "fail" => Ok(Outcome::Fail),
        "killed" => Ok(Outcome::Killed),
        "timeout" => Ok(Outcome::Timeout),
        "queued" => Ok(Outcome::Queued),
        other => Err(CaseError::Outcome(other.to_owned())),
    }
}

fn row_of(value: &Value) -> Result<Row, CaseError> {
    let mut row = Row::new(
        &text(value, "project"),
        &text(value, "target"),
        outcome(&text(value, "outcome"))?,
    );

    row.cache = match value.get("cache").and_then(Value::as_str) {
        Some("hit") => Some(Cache::Hit),
        Some("miss") => Some(Cache::Miss),
        _ => None,
    };
    row.duration_ms = value.get("durationMs").and_then(Value::as_i64);
    row.queue_wait_ms = value.get("queueWaitMs").and_then(Value::as_i64);

    Ok(row)
}

fn row_json(row: &Row) -> Value {
    let mut out = json!({
        "project": row.project,
        "target": row.target,
        "outcome": row.outcome.word(),
    });

    if let Some(cache) = row.cache {
        out["cache"] = json!(match cache {
            Cache::Hit => "hit",
            Cache::Miss => "miss",
        });
    }

    out
}

fn failures_json(failures: &[Failure]) -> Value {
    Value::Array(
        failures
            .iter()
            .map(|failure| json!({ "file": failure.file, "lines": failure.lines }))
            .collect(),
    )
}

fn rows_of(value: &Value) -> Result<Vec<Row>, CaseError> {
    value.as_array().into_iter().flatten().map(row_of).collect()
}

#[test]
fn summaries_read_what_typescript_printed() -> TestResult {
    for case in field(&cases()?, "summaries")?
        .as_array()
        .into_iter()
        .flatten()
    {
        let input = field(case, "input")?;
        let rows = rows_of(field(input, "rows")?)?;
        let failures: Vec<Failure> = field(input, "failures")?
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| Failure {
                file: text(item, "file"),
                lines: list(item, "lines"),
            })
            .collect();
        let rerun = list(input, "rerun");
        let summary = build_summary(&SummaryInput {
            repo: &text(input, "repo"),
            rows: &rows,
            failures: &failures,
            rerun: &rerun,
            total_ms: input.get("totalMs").and_then(Value::as_i64),
        });
        let got = json!({ "text": summary.text, "exitCode": summary.exit_code });

        assert_eq!(got, *field(case, "out")?, "{input}");
    }

    Ok(())
}

#[test]
fn nx_output_reads_as_typescript_reads_it() -> TestResult {
    for case in field(&cases()?, "parsedRuns")?
        .as_array()
        .into_iter()
        .flatten()
    {
        let output = text(case, "output");
        let run = parse_nx_run(&output);
        let blocks: Vec<Value> = run
            .blocks
            .iter()
            .map(|(key, lines)| json!([key, lines]))
            .collect();
        let got = json!({
            "output": output,
            "rows": run.rows.iter().map(row_json).collect::<Vec<_>>(),
            "blocks": blocks,
            "failures": failures_json(&failures_by_file(&run)),
            "rerun": nx_rerun(&run.rows),
        });

        assert_eq!(got, *case, "{output:?}");
    }

    Ok(())
}

#[test]
fn a_header_note_naming_the_cache_in_any_case_is_a_hit() {
    let run = parse_nx_run("> nx run a:t  [Local CACHE]\n> nx run b:t  [existing outputs]\n");
    let cache: Vec<_> = run
        .rows
        .iter()
        .map(|row| row_json(row)["cache"].clone())
        .collect();

    assert_eq!(cache, [json!("hit"), json!("miss")]);
}

#[test]
fn project_lists_and_steps_match() -> TestResult {
    let all = cases()?;

    for case in field(&all, "lists")?.as_array().into_iter().flatten() {
        let got = parse_project_list(&text(case, "output")).map_or(Value::Null, |list| json!(list));

        assert_eq!(got, *field(case, "out")?, "{case}");
    }
    for case in field(&all, "steps")?.as_array().into_iter().flatten() {
        let plan_json = field(case, "plan")?;
        let plan = ChangedPlan {
            vocabulary: WORDS,
            repo: String::new(),
            base: text(plan_json, "base"),
            targets: Vec::new(),
            planner: Some(PLANNER),
            commands: BTreeMap::new(),
            templates: BTreeMap::new(),
            settings: plan_json.clone(),
            changed: None,
            full_suite: Vec::new(),
            per_package: false,
            lint: None,
        };
        let got = nx_step(&plan, &text(case, "project"), &text(case, "target"));

        assert_eq!(json!(got), *field(case, "out")?, "{case}");
    }

    Ok(())
}

struct Script {
    steps: Vec<Value>,
    next: Cell<usize>,
    calls: RefCell<Vec<Value>>,
    logs: RefCell<Vec<String>>,
}

impl Deps for Script {
    fn step(&self, cmd: &[String], kind: StepKind) -> StepResult {
        let at = self.next.get();

        self.next.set(at.saturating_add(1));
        self.calls.borrow_mut().push(json!({
            "cmd": cmd,
            "kind": match kind {
                StepKind::List => "list",
                StepKind::Target => "target",
                StepKind::FullTarget => "full-target",
            },
        }));
        let step =
            self.steps.get(at).cloned().unwrap_or_else(
                || json!({ "code": 0, "output": "", "wallMs": 1000, "queuedMs": 250 }),
            );

        StepResult {
            code: step
                .get("code")
                .and_then(Value::as_i64)
                .and_then(|code| i32::try_from(code).ok())
                .unwrap_or(0),
            output: text(&step, "output"),
            wall_ms: step.get("wallMs").and_then(Value::as_i64).unwrap_or(1),
            queued_ms: step.get("queuedMs").and_then(Value::as_i64),
            queued: step.get("queued").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    fn log(&self, line: &str) {
        self.logs.borrow_mut().push(line.to_owned());
    }
}

#[test]
fn a_run_goes_as_typescript_went() -> TestResult {
    for case in field(&cases()?, "changed")?
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = text(case, "name");
        let plan_json = field(case, "plan")?;
        let plan = ChangedPlan {
            vocabulary: WORDS,
            repo: text(plan_json, "repo"),
            base: text(plan_json, "base"),
            targets: list(plan_json, "targets"),
            planner: plan_json
                .get("nx")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                .then_some(PLANNER),
            commands: plan_json
                .get("commands")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(key, word)| word.as_str().map(|word| (key.clone(), word.to_owned())))
                .collect(),
            templates: BTreeMap::new(),
            settings: plan_json.clone(),
            changed: None,
            full_suite: Vec::new(),
            per_package: false,
            lint: None,
        };
        let script = Script {
            steps: field(case, "steps")?
                .as_array()
                .cloned()
                .unwrap_or_default(),
            next: Cell::new(0),
            calls: RefCell::new(Vec::new()),
            logs: RefCell::new(Vec::new()),
        };
        let code = check_changed(&plan, &script);
        let got =
            json!({ "code": code, "calls": *script.calls.borrow(), "logs": *script.logs.borrow() });

        assert_eq!(got, *field(case, "out")?, "{name}");
    }

    Ok(())
}

#[test]
fn changed_only_lint_runs_one_script_per_config_then_the_other_targets() {
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "app".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["lint".to_owned(), "typecheck".to_owned()],
        planner: None,
        commands: BTreeMap::from([
            ("lint".to_owned(), "eslint .".to_owned()),
            ("typecheck".to_owned(), "tsc".to_owned()),
        ]),
        templates: BTreeMap::new(),
        settings: Value::Null,
        changed: None,
        full_suite: Vec::new(),
        per_package: false,
        lint: Some(ChangedLint {
            script: "/tmp/eslint-changed.mjs".to_owned(),
            root: "/repo".to_owned(),
            groups: Some((
                vec![LintGroup {
                    dir: "apps/web".to_owned(),
                    files: vec!["src/a.ts".to_owned()],
                }],
                Vec::new(),
            )),
        }),
    };
    let script = Script {
        steps: vec![json!({ "code": 1, "output": "a.ts: no-undef" })],
        next: Cell::new(0),
        calls: RefCell::new(Vec::new()),
        logs: RefCell::new(Vec::new()),
    };

    let code = check_changed(&plan, &script);

    let want = json!([
        { "cmd": ["node", "/tmp/eslint-changed.mjs", "/repo/apps/web", "src/a.ts"], "kind": "full-target" },
        { "cmd": ["tsc"], "kind": "target" },
    ]);
    assert_eq!((code, json!(*script.calls.borrow())), (1, want));
}

#[rstest]
#[case::lint_is_the_only_command(Vec::new(), Vec::new(), 0)]
#[case::a_file_under_no_config(Vec::new(), vec!["src/a.ts".to_owned()], 1)]
fn changed_only_lint_alone_sets_the_exit_code(
    #[case] groups: Vec<LintGroup>,
    #[case] orphans: Vec<String>,
    #[case] want: i32,
) {
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "app".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["lint".to_owned(), "typecheck".to_owned()],
        planner: None,
        commands: BTreeMap::new(),
        templates: BTreeMap::new(),
        settings: Value::Null,
        changed: None,
        full_suite: Vec::new(),
        per_package: false,
        lint: Some(ChangedLint {
            script: "/tmp/eslint-changed.mjs".to_owned(),
            root: "/repo".to_owned(),
            groups: Some((groups, orphans)),
        }),
    };
    let script = Script {
        steps: Vec::new(),
        next: Cell::new(0),
        calls: RefCell::new(Vec::new()),
        logs: RefCell::new(Vec::new()),
    };

    assert_eq!(check_changed(&plan, &script), want);
}

#[test]
fn an_nx_lint_target_that_is_not_eslint_still_runs_and_its_time_limit_wins() {
    let plan = ChangedPlan {
        vocabulary: WORDS,
        repo: "app".to_owned(),
        base: "origin/main".to_owned(),
        targets: vec!["lint".to_owned()],
        planner: Some(PLANNER),
        commands: BTreeMap::new(),
        templates: BTreeMap::new(),
        settings: Value::Null,
        changed: None,
        full_suite: Vec::new(),
        per_package: false,
        lint: Some(ChangedLint {
            script: "/tmp/eslint-changed.mjs".to_owned(),
            root: "/repo".to_owned(),
            groups: Some((Vec::new(), vec!["src/a.ts".to_owned()])),
        }),
    };
    let script = Script {
        steps: vec![
            json!({ "code": 0, "output": r#"["web","core"]"# }),
            json!({ "code": 0, "output": r#"{"targets":{"lint":{"executor":"@nx/eslint:lint"}}}"# }),
            json!({ "code": 0, "output": r#"{"targets":{"lint":{"executor":"@monodon/rust:lint"}}}"# }),
            json!({ "code": 124, "output": "" }),
        ],
        next: Cell::new(0),
        calls: RefCell::new(Vec::new()),
        logs: RefCell::new(Vec::new()),
    };

    assert_eq!(check_changed(&plan, &script), 124);
}

#[rstest]
#[case::executor(r#"{"targets":{"lint":{"executor":"@nx/eslint:lint"}}}"#, true)]
#[case::inferred(
    r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"eslint ."}}}}"#,
    true
)]
#[case::paths(
    r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"eslint src"}}}}"#,
    true
)]
#[case::clippy(
    r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"cargo clippy"}}}}"#,
    false
)]
#[case::unreadable("boom", false)]
fn only_an_eslint_target_is_replaced(#[case] project: &str, #[case] want: bool) {
    assert_eq!(runs_eslint(project, WORDS), want);
}
