//! The runner against a real folder tree and a fake program: what is judged again at approval, what is recorded, and the real spawn.

use pretty_assertions::assert_eq;

use super::testkit::{ID, NOW, clock, finished, lines, rig, store, strings, with_runner};
use super::{
    Decision, ExecInput, Plan, RequestEnv, RunCtx, approve, execute, preflight, safe_path,
    scrubbed_env,
};
use crate::store::{Finished, Status, argv_key_of, list_grants, read_request};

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

#[test]
fn the_path_keeps_only_absolute_folders_outside_the_workspaces() {
    assert_eq!(
        safe_path(Some("/usr/bin:rel/bin:/ws/w1/bin:/opt/x:/ws:"), "/ws"),
        strings(&["/usr/bin", "/opt/x"])
    );
    assert_eq!(safe_path(None, "/ws"), Vec::<String>::new());
}

#[test]
fn only_identity_variables_and_the_configured_ones_pass() {
    let rig = rig();
    let pass = strings(&["SECRET_TOKEN"]);

    let env = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        scrubbed_env(
            &RunCtx {
                pass_env: &pass,
                ..*ctx
            },
            "w1",
        )
    });
    let plain = with_runner(&rig, &finished(Some(0), ""), |ctx| scrubbed_env(ctx, "w1"));

    assert_eq!(
        (
            env.get("SECRET_TOKEN").map(String::as_str),
            plain.get("SECRET_TOKEN"),
            plain.get("HOME").map(String::as_str),
            plain.get("GIT_CONFIG_KEY_0").map(String::as_str),
        ),
        (Some("leak"), None, Some("/home/me"), Some("core.fsmonitor"))
    );
}

#[test]
fn a_git_whose_repository_config_runs_a_program_is_stopped() {
    let rig = rig();
    let git = rig.bin.join("git");

    std::fs::write(&git, "#!/bin/sh\n").expect("git");
    std::fs::set_permissions(&git, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    let record = store(&rig, |found| found.argv = strings(&["git", "status"]));
    let plan = |key: &str| {
        with_runner(&rig, &finished(Some(0), ""), |ctx| {
            let keys = |_: &str, _: &str, _: &RequestEnv| vec![key.to_owned()];

            preflight(
                &record,
                &RunCtx {
                    config_keys: &keys,
                    ..*ctx
                },
            )
        })
    };

    for key in [
        "filter.lfs.clean",
        "diff.x.textconv",
        "Credential.https://h.Helper",
        "core.alternateRefsCommand",
        "include.path",
    ] {
        match plan(key) {
            Plan::Stop { reason, .. } => assert_eq!(
                reason,
                format!(
                    "this repository's own git config sets {key}, which runs a program: the user must look at it first"
                )
            ),
            Plan::Run { .. } => panic!("{key} ran"),
        }
    }

    for key in ["user.name", "core.bare"] {
        assert!(matches!(plan(key), Plan::Run { .. }), "{key} stopped");
    }
}

#[test]
fn only_git_asks_the_repository_for_its_keys() {
    let rig = rig();
    let record = store(&rig, |_| {});

    let plan = with_runner(&rig, &finished(Some(0), ""), |ctx| {
        let keys = |_: &str, _: &str, _: &RequestEnv| vec!["filter.x.clean".to_owned()];

        preflight(
            &record,
            &RunCtx {
                config_keys: &keys,
                ..*ctx
            },
        )
    });

    assert!(matches!(plan, Plan::Run { .. }));
}

#[test]
fn a_folder_swapped_for_a_symlink_or_removed_after_submit_does_not_run() {
    let rig = rig();
    let record = store(&rig, |_| {});
    let folder = rig.root.join("w1/repo");
    let run = || with_runner(&rig, &finished(Some(0), ""), |ctx| preflight(&record, ctx));

    assert!(matches!(run(), Plan::Run { .. }));
    std::fs::remove_dir(&folder).expect("remove");
    std::os::unix::fs::symlink(&rig.bin, &folder).expect("symlink");
    assert!(matches!(run(), Plan::Stop { .. }));
    std::fs::remove_file(&folder).expect("unlink");
    assert!(matches!(run(), Plan::Stop { .. }));
}
