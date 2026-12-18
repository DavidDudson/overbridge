//! The runner against a real folder tree and a fake program: what is judged again at approval, what is recorded, and the real spawn.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Decision, ExecInput, RequestEnv, RunCtx, approve, execute};
use crate::store::{Finished, Record, Status, argv_key_of, digest_of, list_grants, read_request};

const NOW: i64 = 1_800_000_000_000;
const ID: &str = "0e1bb5907c140f1bd29db31b0a160e1c";

/// A workspaces root with one workspace and folder, a bin folder with one executable, and a meta folder.
struct Rig {
    root: PathBuf,
    bin: PathBuf,
    meta: PathBuf,
    calls: RefCell<Vec<(String, Vec<String>, RequestEnv)>>,
    _held: [TempDir; 3],
}

fn rig() -> Rig {
    let held = [(); 3].map(|()| tempfile::tempdir().expect("temp dir"));
    let [root, bin, meta] = [0, 1, 2].map(|at| {
        held.get(at)
            .expect("folder")
            .path()
            .canonicalize()
            .expect("canonical")
    });

    fs::create_dir_all(root.join("w1/repo")).expect("workspace folder");
    let tool = bin.join("tool");

    fs::write(&tool, "#!/bin/sh\n").expect("tool");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("executable");

    Rig {
        root,
        bin,
        meta,
        calls: RefCell::new(Vec::new()),
        _held: held,
    }
}

fn finished(exit: Option<i64>, output: &str) -> Finished {
    Finished {
        exit,
        timed_out: false,
        truncated: false,
        output: output.to_owned(),
        ms: 7,
        signal: None,
    }
}

/// Run `then` with a runner whose spawn records its input and returns `result`.
fn with_runner<Out>(rig: &Rig, result: &Finished, then: impl FnOnce(&RunCtx<'_>) -> Out) -> Out {
    let path = rig.bin.to_string_lossy().into_owned();
    let lookup = |name: &str| match name {
        "PATH" => Some(path.clone()),
        "HOME" => Some("/home/me".to_owned()),
        "SECRET_TOKEN" => Some("leak".to_owned()),
        _ => None,
    };
    let real = |text: &str| {
        ob_guard::paths::real_path(Path::new(text))
            .to_string_lossy()
            .into_owned()
    };
    let spawn = |input: &ExecInput| {
        rig.calls
            .borrow_mut()
            .push((input.name.clone(), input.args.clone(), input.env.clone()));

        result.clone()
    };
    let no_keys = |_: &str, _: &str, _: &RequestEnv| Vec::new();
    let root = rig.root.to_string_lossy().into_owned();

    then(&RunCtx {
        root: &root,
        meta: &rig.meta,
        home: "/home/me",
        env: &lookup,
        real: &real,
        pass_env: &[],
        output_bytes: 40,
        grant_ms: 1000,
        exec: &spawn,
        config_keys: &no_keys,
    })
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// A pending request file for workspace w1, with the digest its content carries.
fn store(rig: &Rig, edit: impl FnOnce(&mut Record)) -> Record {
    let mut record = Record {
        id: ID.to_owned(),
        argv: strings(&["tool", "go"]),
        cwd: rig.root.join("w1/repo").to_string_lossy().into_owned(),
        ws: "w1".to_owned(),
        why: "because".to_owned(),
        tainted: false,
        taint: Vec::new(),
        created_at: NOW,
        expires_at: NOW + 600_000,
        timeout_ms: 120_000,
        status: Status::Pending,
        digest: String::new(),
        permission: false,
        started_at: None,
        refusal: None,
        result: None,
    };

    edit(&mut record);
    record.digest = digest_of(&record);
    let mut file = json!({
        "v": 1, "id": record.id, "argv": record.argv, "tainted": record.tainted, "taint": record.taint,
        "status": "pending", "cwd": record.cwd, "ws": record.ws, "why": record.why,
        "argvKey": argv_key_of(&record.argv), "digest": record.digest, "createdAt": record.created_at,
        "expiresAt": record.expires_at, "timeoutMs": record.timeout_ms,
    });

    if record.permission {
        file["kind"] = json!("permission");
    }
    let dir = rig.meta.join("requests");

    fs::create_dir_all(&dir).expect("requests dir");
    fs::write(dir.join(format!("{ID}.json")), file.to_string()).expect("request file");

    record
}

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect()
}

fn clock() -> i64 {
    NOW + 1
}

#[test]
fn approving_once_runs_the_program_and_records_the_result() {
    let rig = rig();
    let record = store(&rig, |_| {});
    let result = finished(Some(0), "built token=hunter2\n");

    let outcome = with_runner(&rig, &result, |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });
    let done = outcome.expect("approved");
    let calls = rig.calls.borrow();
    let (name, args, env) = calls.first().expect("one spawn");

    assert_eq!(
        (done.status, done.result.map(|found| found.output)),
        (Status::Done, Some("built token=***\n".to_owned()))
    );
    assert_eq!((name.as_str(), args), ("tool", &strings(&["go"])));
    assert_eq!(
        (
            env.get("PATH"),
            env.get("TERM"),
            env.get("SECRET_TOKEN"),
            env.get("GIT_CONFIG_COUNT")
        ),
        (
            Some(&rig.bin.to_string_lossy().into_owned()),
            Some(&"dumb".to_owned()),
            None,
            Some(&"12".to_owned())
        )
    );
    let events: Vec<String> = lines(&rig.meta.join("requests/audit.jsonl"))
        .iter()
        .map(|line| line["event"].as_str().expect("event").to_owned())
        .collect();

    assert_eq!(events, strings(&["running", "done"]));
    assert_eq!(list_grants(&rig.meta, NOW), Vec::new());
}

#[test]
fn a_nonzero_exit_is_a_failed_request() {
    let rig = rig();
    let record = store(&rig, |_| {});

    let outcome = with_runner(&rig, &finished(Some(2), ""), |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });

    assert_eq!(outcome.expect("ran").status, Status::Failed);
}

#[test]
fn output_is_cut_after_redaction_to_the_limit() {
    let rig = rig();
    let record = store(&rig, |_| {});
    let long = format!("{}\n", "x".repeat(100));

    let outcome = with_runner(&rig, &finished(Some(0), &long), |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });

    assert_eq!(
        outcome.expect("ran").result.map(|found| found.output.len()),
        Some(40)
    );
}

#[test]
fn a_changed_request_does_not_run() {
    let rig = rig();
    store(&rig, |_| {});

    let outcome = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Once, "stale", ctx, &clock)
    });

    assert_eq!(
        (outcome.map(|found| found.id), rig.calls.borrow().len()),
        (
            Err("the request changed since it was shown: look again".to_owned()),
            0
        )
    );
}

#[test]
fn a_tainted_request_is_approved_once_only() {
    let rig = rig();
    let record = store(&rig, |found| {
        found.tainted = true;
        found.taint = strings(&["web page"]);
    });

    let outcome = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Workspace, &record.digest, ctx, &clock)
    });

    assert_eq!(
        outcome.map(|found| found.id),
        Err("a tainted request can only be approved once".to_owned())
    );
}

#[test]
fn a_workspace_approval_leaves_a_grant_for_the_same_argv_and_folder() {
    let rig = rig();
    let record = store(&rig, |_| {});

    with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Workspace, &record.digest, ctx, &clock)
    })
    .expect("approved");
    let grants = list_grants(&rig.meta, NOW);

    assert_eq!(
        grants
            .iter()
            .map(|grant| (grant.ws.as_str(), grant.argv_key.clone(), grant.expires_at))
            .collect::<Vec<_>>(),
        vec![("w1", argv_key_of(&record.argv), NOW + 1 + 1000)]
    );
}

#[test]
fn a_folder_outside_the_workspace_is_refused_at_approval() {
    let rig = rig();
    let record = store(&rig, |found| {
        found.cwd = rig.bin.to_string_lossy().into_owned();
    });

    let outcome = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });
    let after = read_request(&rig.meta, ID).expect("still readable");

    assert_eq!(
        (
            outcome.map(|found| found.id),
            after.status,
            rig.calls.borrow().len()
        ),
        (
            Err(format!(
                "the folder {} is not inside workspace w1",
                record.cwd
            )),
            Status::Refused,
            0
        )
    );
}

#[test]
fn a_program_missing_from_the_safe_path_is_refused() {
    let rig = rig();
    let record = store(&rig, |found| found.argv = strings(&["nothere"]));

    let outcome = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });

    assert_eq!(
        outcome.map(|found| found.id),
        Err("nothere is not an executable on a safe PATH".to_owned())
    );
}

#[test]
fn a_permission_prompt_is_allowed_once_and_runs_nothing() {
    let rig = rig();
    let record = store(&rig, |found| found.permission = true);

    let workspace = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Workspace, &record.digest, ctx, &clock)
    });
    let once = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        approve(ID, Decision::Once, &record.digest, ctx, &clock)
    });

    assert_eq!(
        (
            workspace.map(|found| found.id),
            once.map(|found| found.status),
            rig.calls.borrow().len()
        ),
        (
            Err("a permission prompt can only be allowed once".to_owned()),
            Ok(Status::Done),
            0
        )
    );
}

fn spawn(script: &str, timeout_ms: i64) -> Finished {
    execute(&ExecInput {
        program: "/bin/sh".to_owned(),
        name: "sh".to_owned(),
        args: strings(&["-c", script]),
        cwd: "/".to_owned(),
        env: RequestEnv::from([("PATH".to_owned(), std::env::var("PATH").unwrap_or_default())]),
        timeout_ms,
        output_bytes: 64,
    })
}

#[test]
fn a_real_spawn_returns_both_streams_and_the_exit_code() {
    let result = spawn("printf out; printf err >&2; exit 3", 10_000);

    assert_eq!(
        (
            result.exit,
            result.timed_out,
            result.output.contains("out"),
            result.output.contains("err")
        ),
        (Some(3), false, true, true)
    );
}

#[test]
fn a_real_spawn_that_dies_of_a_signal_reports_it() {
    let result = spawn("kill -9 $$", 10_000);

    assert_eq!(
        (result.exit, result.signal.as_deref()),
        (Some(137), Some("SIGKILL"))
    );
}

#[test]
fn a_real_spawn_past_its_timeout_is_killed_with_no_exit() {
    let result = spawn("sleep 30", 200);

    assert_eq!((result.exit, result.timed_out), (None, true));
}

#[test]
fn a_real_spawn_cuts_output_at_the_limit_and_says_so() {
    let result = spawn("head -c 500 /dev/zero | tr '\\0' x", 10_000);

    assert_eq!((result.output.len(), result.truncated), (64, true));
}

#[test]
fn a_real_spawn_of_a_missing_program_says_it_could_not_start() {
    let result = execute(&ExecInput {
        program: "/nonexistent/prog".to_owned(),
        name: "prog".to_owned(),
        args: Vec::new(),
        cwd: "/".to_owned(),
        env: RequestEnv::new(),
        timeout_ms: 1000,
        output_bytes: 64,
    });

    assert_eq!(
        (result.exit, result.output.starts_with("could not start: ")),
        (None, true)
    );
}
