//! `ci rerun|logs` against recorded TypeScript output (`tests/golden/ci/<case>.{world.json,out}`) over a fake process boundary (checks
//! read, `gh run rerun`, log reads).

use ob_provider_github_actions_run::CI;
use std::cell::Cell;
use std::path::{Path, PathBuf};

use ob_cli::{Env, GitCli};
use ob_forge::{CheckRow, LogTarget};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

use super::real::served;
use super::rerun::{Settle, rerun_with};
use super::rows::read_rows;
use super::{Host, Reply, Unreadable, logs::logs_with, run, tail_of};
use crate::pr_target::Target;
use crate::{Io, NoServer};
use ob_forge::CiRuns;
use ob_ghcli::GhOut;

struct World {
    value: Value,
    reads: Cell<usize>,
}

impl Host for World {
    fn rows(&self, _target: &Target) -> Result<Vec<CheckRow>, Unreadable> {
        let list = self.value["rows"].as_array().cloned().unwrap_or_default();
        let at = self.reads.get().min(list.len().saturating_sub(1));

        self.reads.set(self.reads.get().saturating_add(1));
        match list.get(at) {
            Some(Value::String(why)) => Err(Unreadable(why.clone())),
            Some(rows) => Ok(serde_json::from_value(rows.clone()).unwrap_or_default()),
            None => Ok(Vec::new()),
        }
    }

    fn gh_ok(&self, _dir: &Path, _args: &[&str]) -> bool {
        self.value["rerunOk"].as_bool().unwrap_or(false)
    }

    fn log(&self, _slug: &str, target: &LogTarget) -> Reply {
        let key = match target {
            LogTarget::Job(job) => format!("job:{job}"),
            LogTarget::Run(run) => format!("run:{run}"),
        };

        served(&self.value["replies"][key.as_str()].to_string())
            .unwrap_or_else(|| panic!("no reply for {key}"))
    }

    fn pause(&self, _millis: u64) {}

    fn runs(&self) -> CiRuns {
        CI.runs
    }
}

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/ci")
}

fn target() -> Target {
    Target {
        slug: "o/r".to_owned(),
        pr: 7,
        dir: PathBuf::from("/wt"),
        head: None,
    }
}

/// What the recorder wrote for the case.
fn replay(world: &Value) -> String {
    let kind = world["kind"].as_str().unwrap_or_default().to_owned();
    let tail = world["tail"]
        .as_u64()
        .and_then(|lines| usize::try_from(lines).ok())
        .unwrap_or(40);
    let host = World {
        value: world.clone(),
        reads: Cell::new(0),
    };

    if kind == "rerun" {
        let meta = tempfile::tempdir().unwrap();

        if let Some(counts) = world.get("counts") {
            std::fs::write(meta.path().join("ci-reruns.json"), format!("{counts}\n")).unwrap();
        }
        let check = world["check"].as_str().unwrap_or_default();
        let (line, code) = rerun_with(
            &host,
            &target(),
            check,
            meta.path(),
            Settle {
                tries: 3,
                millis: 0,
            },
        );
        let counts = std::fs::read_to_string(meta.path().join("ci-reruns.json"))
            .unwrap_or_else(|_| "(none)\n".to_owned());

        return format!("exit {code}\n--- out\n{line}\n--- counts\n{counts}");
    }
    let run_id = world["run"].as_str();
    let wanted = run_id.map(|id| LogTarget::Run(id.to_owned()));
    let (text, code) = logs_with(&host, &target(), wanted.as_ref(), tail);

    format!("exit {code}\n--- out\n{text}")
}

#[test]
fn a_job_id_reads_that_jobs_log_with_no_rerun_hint() {
    let host = World {
        value: json!({ "replies": { "job:5": { "ok": true, "sections": [{ "job": "build", "step": "test", "lines": ["boom"], "total": 1 }], "cached": true, "live": false } } }),
        reads: Cell::new(0),
    };
    let wanted = LogTarget::Job("5".to_owned());

    assert_eq!(
        logs_with(&host, &target(), Some(&wanted), 40),
        (
            "job 5 [cached]\n== job 'build', step 'test' (1 lines)\nboom\n".to_owned(),
            0
        )
    );
}

#[test]
fn every_case_prints_what_typescript_printed() {
    let mut names: Vec<String> = std::fs::read_dir(golden())
        .unwrap()
        .filter_map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()?
                .strip_suffix(".world.json")
                .map(str::to_owned)
        })
        .collect();

    names.sort();
    assert_eq!(
        names.len(),
        31,
        "a case went missing or was added without its golden"
    );

    for name in names {
        let world: Value = serde_json::from_str(
            &std::fs::read_to_string(golden().join(format!("{name}.world.json"))).unwrap(),
        )
        .unwrap();
        let want = std::fs::read_to_string(golden().join(format!("{name}.out"))).unwrap();

        assert_eq!(replay(&world), want, "{name}");
    }
}

fn said(ok: bool, code: Option<i32>, stdout: &str, stderr: &str) -> GhOut {
    GhOut {
        ok,
        code,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

fn checks(rows: &Value) -> String {
    rows.to_string()
}

#[test]
fn checks_read_from_gh_when_no_server_answers_and_a_pushed_head_is_tied_to_the_pr() {
    let rows = json!([{"name": "lint", "state": "SUCCESS", "bucket": "pass", "link": "l"}]);
    let mut here = target();
    let ask = |args: &[&str]| match args {
        ["pr", "checks", ..] => said(false, Some(8), &checks(&rows), ""),
        ["pr", "view", ..] => said(true, Some(0), "bbbbbbbbbbbb\n", ""),
        _ => said(false, None, "", "unexpected"),
    };

    assert_eq!(
        read_rows(ob_provider_github_run::FORGE, &here, None, &ask)
            .unwrap()
            .len(),
        1
    );
    here.head = Some("aaaaaaaaaaaa".to_owned());
    let tied = read_rows(ob_provider_github_run::FORGE, &here, None, &ask).unwrap();

    assert_eq!(tied.len(), 2);
    assert_eq!(tied[1].state, "PENDING");
    assert!(
        tied[1]
            .name
            .starts_with("GitHub's head bbbbbbb is not local HEAD aaaaaaa")
    );
}

#[rstest]
#[case(said(false, Some(1), "", "no auth"), "no auth")]
#[case(said(false, Some(8), "", ""), "gh pr checks exited 8 with no output")]
#[case(said(false, None, "", ""), "gh pr checks exited null with no output")]
#[case(
    said(true, Some(0), "nope", ""),
    "gh pr checks printed something that is not JSON"
)]
#[case(said(true, Some(0), "{}", ""), "gh pr checks did not print a list")]
fn an_unreadable_gh_answer_says_why(#[case] answer: GhOut, #[case] why: &str) {
    let ask = |_: &[&str]| GhOut {
        ok: answer.ok,
        code: answer.code,
        stdout: answer.stdout.clone(),
        stderr: answer.stderr.clone(),
    };

    assert_eq!(
        read_rows(ob_provider_github_run::FORGE, &target(), None, &ask),
        Err(Unreadable(why.to_owned()))
    );
}

#[test]
fn a_pr_head_gh_cannot_read_leaves_the_checks_unreadable() {
    let mut here = target();

    here.head = Some("a".repeat(12));
    let ask = |args: &[&str]| match args {
        ["pr", "checks", ..] => said(true, Some(0), "[]", ""),
        _ => said(false, Some(1), "", ""),
    };

    assert_eq!(
        read_rows(ob_provider_github_run::FORGE, &here, None, &ask),
        Err(Unreadable(
            "gh pr view could not read the PR head, so the checks cannot be tied to this commit"
                .to_owned()
        ))
    );
}

#[test]
fn the_served_view_answers_without_gh() {
    let mut here = target();
    let local = "a".repeat(40);

    here.head = Some(local.clone());
    let body = json!({"view": {"headRefOid": local, "statusCheckRollup": [{"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "u"}]}}).to_string();
    let never = |_: &[&str]| said(false, None, "", "gh must not run");
    let rows = read_rows(
        ob_provider_github_run::FORGE,
        &here,
        Some(&(200, body)),
        &never,
    )
    .unwrap();

    assert_eq!(
        (rows.len(), rows[0].name.as_str(), rows[0].link.as_str()),
        (1, "lint", "u")
    );
}

#[rstest]
#[case(r#"{"ok":true,"sections":[{"job":"j","step":"s","lines":["a"],"total":3}],"cached":true,"live":false,"conclusion":"failure"}"#, true)]
#[case(r#"{"ok":false,"reason":"limited","paused":true}"#, true)]
#[case(r#"{"ok":false}"#, false)]
#[case("[]", false)]
#[case("not json", false)]
fn a_server_reply_is_read_only_when_it_has_the_shape(#[case] body: &str, #[case] read: bool) {
    assert_eq!(served(body).is_some(), read);
}

fn stderr_of(args: &[&str]) -> (i32, String) {
    let env = Env {
        root: PathBuf::from("/nonexistent"),
        cwd: PathBuf::from("/nonexistent"),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 0,
        out: &mut out,
        err: &mut err,
    };
    let code = match run(
        &env,
        &GitCli,
        (&NoServer, CI.runs, ob_provider_github_run::FORGE),
        args,
        &mut io,
    ) {
        crate::Exit::Code(code) => code,
        crate::Exit::Fallback => -1,
    };

    (code, String::from_utf8(err).unwrap())
}

#[rstest]
#[case(&["wait", "app", "--pr", "7"], "overbridge: nothing waits on CI. Push, then stop.")]
#[case(&[], "overbridge: usage: overbridge ci rerun [repo]")]
#[case(&["nope"], "overbridge: usage: overbridge ci rerun [repo]")]
#[case(&["rerun", "a", "b"], "overbridge: usage: overbridge ci rerun [repo]")]
#[case(&["rerun"], "overbridge: usage: overbridge ci rerun [repo]")]
#[case(&["logs", "--bogus"], "overbridge: Unknown option '--bogus'\n")]
#[case(&["logs", "--tail", "0"], "overbridge: --tail takes a number of lines, not '0'\n")]
#[case(&["logs", "--tail=x1"], "overbridge: --tail takes a number of lines, not 'x1'\n")]
#[case(&["logs", "--run", "12x"], "overbridge: --run takes a run id and excludes --pr\n")]
#[case(&["logs", "--run", "12", "--pr", "3"], "overbridge: --run takes a run id and excludes --pr\n")]
#[case(&["logs", "--job", "x"], "overbridge: --job takes a job id and excludes --pr\n")]
#[case(&["logs", "--job", "1", "--pr", "3"], "overbridge: --job takes a job id and excludes --pr\n")]
#[case(&["logs", "--job", "1", "--run", "2"], "overbridge: give one of --run and --job\n")]
#[case(&["logs", "--job", "12"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
#[case(&["logs", "--run", "12"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
#[case(&["rerun", "--check", "x"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
fn a_bad_command_line_is_refused_in_typescripts_words(#[case] args: &[&str], #[case] start: &str) {
    let (code, text) = stderr_of(args);

    assert_eq!(code, 1);
    assert!(text.starts_with(start), "{text}");
}

#[rstest]
#[case("40", Some(40))]
#[case(" 7 ", Some(7))]
#[case("1e2", Some(100))]
#[case("0x10", Some(16))]
#[case("5.0", Some(5))]
#[case("0", None)]
#[case("-3", None)]
#[case("2.5", None)]
#[case("", None)]
#[case("abc", None)]
#[case("inf", None)]
fn tail_reads_as_javascript_numbers(#[case] text: &str, #[case] want: Option<usize>) {
    assert_eq!(tail_of(text), want);
}
