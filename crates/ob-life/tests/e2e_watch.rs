//! `watch wake` refusals and the `watch effect` kinds, each checked before anything is sent.

mod common;
mod exe;
mod fake_list;
mod fake_obd;

use rstest::rstest;

use common::{Opts, Res, drive, drive_with, world};
use fake_list::FakeList;
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn wake(reference: &str) -> Res<(i32, String, String)> {
    let world = world("send")?;
    let words = ["watch".to_owned(), "wake".to_owned(), reference.to_owned()];
    let ran = drive(&world, None, &words, &[])?;

    Ok((ran.code, ran.out, ran.err))
}

#[test]
fn a_reference_that_is_not_a_pr_is_refused() -> Res<()> {
    assert_eq!(
        wake("nonsense")?,
        (
            1,
            String::new(),
            "overbridge: not a PR reference: nonsense. Pass owner/repo#number".to_owned()
        )
    );

    Ok(())
}

#[test]
fn a_pr_missing_from_the_prs_list_is_refused() -> Res<()> {
    assert_eq!(
        wake("o/r#7")?,
        (
            1,
            String::new(),
            "overbridge: o/r#7 is not open on the @prs list. Refresh it with r first".to_owned()
        )
    );

    Ok(())
}

/// Runs the local-review tick over an idle, marked `w2` with `approved` as its approvals: the reply and the state after it.
fn local_review_tick(approved: serde_json::Value, roles: &str) -> Res<(String, serde_json::Value)> {
    let world = world("send")?;
    let meta = world.root.join(".overbridge");
    std::fs::write(meta.join("repo-roles.json"), roles)?;
    let head = std::process::Command::new("git")
        .args([
            "-C",
            &world.root.join("w2/app").display().to_string(),
            "rev-parse",
            "HEAD",
        ])
        .output()?;
    let sha = String::from_utf8(head.stdout)?.trim().to_owned();
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    let mark = serde_json::json!({"summary": "s", "at": "2026-01-01T00:00:00.000Z", "heads": {"app": sha}});

    state
        .pointer_mut("/workspaces/w2")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("no w2 record")?
        .insert("localReview".to_owned(), mark);
    state
        .as_object_mut()
        .ok_or("state is not a mapping")?
        .insert("reviewApproved".to_owned(), approved);
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;

    std::fs::write(
        meta.join("agent/w2.json"),
        format!(
            r#"{{"state":"idle","at":{}}}"#,
            now.saturating_sub(7_200_000)
        ),
    )?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "local-review"]),
        Opts {
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    Ok((ran.out.trim().to_owned(), after))
}

#[test]
fn an_idle_local_review_workspace_is_iceboxed() -> Res<()> {
    let (reply, after) = local_review_tick(serde_json::json!({}), "{}")?;

    assert_eq!(reply, r#"{"ok":true,"value":["w2"]}"#);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "local review"
    );

    Ok(())
}

#[test]
fn an_approved_local_review_is_not_iceboxed() -> Res<()> {
    let approved = serde_json::json!({ "w2": "2026-01-01T00:00:00.000Z" });
    let (reply, after) = local_review_tick(approved, "{}")?;

    assert_eq!(reply, r#"{"ok":true,"value":[]}"#);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"],
        serde_json::Value::Null
    );

    Ok(())
}

#[test]
fn a_repo_you_administer_is_not_iceboxed_for_local_review() -> Res<()> {
    let roles = r#"{"app":"ADMIN"}"#;
    let (reply, after) = local_review_tick(serde_json::json!({}), roles)?;

    assert_eq!(reply, r#"{"ok":true,"value":[]}"#);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"],
        serde_json::Value::Null
    );

    Ok(())
}

/// A `gh` that answers every call with `reply`, put first on `PATH`.
fn fake_gh(dir: &std::path::Path, reply: &str) -> Res<String> {
    let bin = dir.join("bin");

    std::fs::create_dir_all(&bin)?;
    let script = bin.join("gh");

    exe::write(&script, format!("#!/bin/sh\ncat <<'EOF'\n{reply}\nEOF\n"))?;

    Ok(format!("{}:{}", bin.display(), std::env::var("PATH")?))
}

#[test]
fn a_blocker_pr_that_does_not_exist_is_marked_gone() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["iceboxed"] = serde_json::json!({
        "since": "2026-12-01T00:00:00.000Z",
        "blocked": {"onPr": {"slug": "o/r", "pr": 7}}
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let path = fake_gh(&world.root, r#"{"data":{"repository":{"i7":null}}}"#)?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out, r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        ran.err,
        "w2 stays iceboxed: o/r#7 does not exist. Run `overbridge thaw w2` or block it on something else"
    );
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["blocked"]["gone"]["why"],
        "o/r#7 does not exist"
    );

    Ok(())
}

#[test]
fn a_blocker_pr_that_cannot_be_read_is_left_alone() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["iceboxed"] = serde_json::json!({
        "since": "2026-12-01T00:00:00.000Z",
        "blocked": {"onPr": {"slug": "o/r", "pr": 7}}
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let path = fake_gh(&world.root, "not json")?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out, r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["blocked"].get("gone"),
        None
    );

    Ok(())
}

#[test]
fn a_blocked_cleanup_mark_is_dropped_once_its_dependency_closed() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["cleanup"]["reason"] = "blocked: depends on #860".into();
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/r.git\"\n",
    )?;
    let path = fake_gh(
        &world.root,
        r#"{"data":{"repository":{"i860":{"__typename":"Issue","number":860,"title":"t","state":"CLOSED","url":"u","labels":{"nodes":[]}}}}}"#,
    )?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "blockers"]),
        Opts {
            extra: &[("PATH", &path)],
            stdin: "{}",
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.err, "w2: cleanup mark dropped: #860 closed");
    assert_eq!(after["workspaces"]["w2"].get("cleanup"), None);

    Ok(())
}

/// Turn on `review-env` in the root config and write the reviews list as read at `at` with `rows`.
fn review_world(at: u64, rows: &serde_json::Value) -> Res<(common::World, FakeList)> {
    let world = world("send")?;
    std::fs::write(
        world.root.join("config.yml"),
        "review-env:\n  enabled: true\n",
    )?;
    let list = serde_json::to_string(&serde_json::json!({"at": at, "rows": rows}))?;

    Ok((world, FakeList::start("reviews", list)?))
}

fn now_ms() -> Res<u64> {
    Ok(u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?)
}

#[test]
fn a_stale_reviews_list_finishes_nothing() -> Res<()> {
    let (world, list) = review_world(1, &serde_json::json!([]))?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["review"] = serde_json::json!({
        "slug": "o/r", "pr": 7, "status": "posted", "since": "2026-12-01T00:00:00.000Z"
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        Opts {
            extra: &[],
            stdin: "{}",
            obd: Some(&list.api),
            ..Opts::default()
        },
    )?;

    assert_eq!(
        ran.out,
        r#"{"ok":true,"value":{"opened":[],"refreshed":[],"removed":[],"failed":[],"log":[]}}"#,
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn an_unknown_reviews_list_removes_no_environment() -> Res<()> {
    let (world, _list) = review_world(now_ms()?, &serde_json::json!([]))?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["review"] = serde_json::json!({
        "slug": "o/r", "pr": 7, "status": "posted", "since": "2026-12-01T00:00:00.000Z"
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        Opts {
            stdin: "{}",
            ..Opts::default()
        },
    )?;

    assert_eq!(
        ran.out,
        r#"{"ok":true,"value":{"opened":[],"refreshed":[],"removed":[],"failed":[],"log":[]}}"#,
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn review_env_off_does_nothing() -> Res<()> {
    let world = world("send")?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
    )?;

    assert_eq!(ran.out, r#"{"ok":true,"value":null}"#, "{}", ran.err);

    Ok(())
}

#[rstest]
#[case::opened(5, (1, 0), Some("feat/five"))]
#[case::undone_when_the_pr_cannot_be_checked_out(99, (0, 1), None)]
fn a_requested_review_gets_an_environment_with_its_agent_on_the_server(
    #[case] number: u64,
    #[case] counts: (usize, usize),
    #[case] branch: Option<&str>,
) -> Res<()> {
    let world = world("checkout")?;
    let hooked = world.root.join("hook-ran");
    std::fs::write(
        world.root.join("config.yml"),
        format!(
            "review-env:\n  enabled: true\ndefaults:\n  hooks:\n    post-checkout:\n      - touch '{}'\n",
            hooked.display()
        ),
    )?;
    std::fs::create_dir_all(world.root.join("claude-config"))?;
    // the reviews list names GitHub repos, which the registry matches by url
    let registry = world.root.join("repos.toml");
    let repos = std::fs::read_to_string(&registry)?
        .lines()
        .map(|line| {
            if line.starts_with("url") {
                r#"url = "git@github.com:o/app.git""#
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&registry, repos)?;
    let rows = serde_json::json!({"at": now_ms()?, "rows": [{
        "repo": "o/app", "number": number, "url": "https://github.com/o/r/pull/5", "draft": false
    }]});
    let list = FakeList::start("reviews", rows.to_string())?;
    let home = world.root.join("home").to_string_lossy().into_owned();
    let path = format!(
        "{}:{}",
        world.root.join("bin").display(),
        std::env::var("PATH")?
    );

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        Opts {
            extra: &[
                ("PATH", path.as_str()),
                ("HOME", home.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ],
            stdin: "{}",
            obd: Some(&list.api),
            ..Opts::default()
        },
    )?;

    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;
    let env = &state["workspaces"][format!("review-app-{number}")];
    let report: serde_json::Value = serde_json::from_str(&ran.out)?;
    let count = |key: &str| report["value"][key].as_array().map_or(0, Vec::len);
    assert_eq!(
        (
            (count("opened"), count("failed")),
            env["repos"]["app"]["branch"].as_str()
        ),
        (counts, branch),
        "{} {}",
        ran.out,
        ran.err
    );
    assert!(!hooked.exists(), "a hook ran over the PR: {}", ran.err);

    Ok(())
}

#[test]
fn a_posted_review_whose_request_is_gone_is_removed_unless_it_holds_work() -> Res<()> {
    let (world, list) = review_world(now_ms()?, &serde_json::json!([]))?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["review"] = serde_json::json!({
        "slug": "o/r", "pr": 7, "status": "posted", "since": "2026-12-01T00:00:00.000Z"
    });
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "reviews"]),
        Opts {
            extra: &[],
            stdin: "{}",
            obd: Some(&list.api),
            ..Opts::default()
        },
    )?;
    let value: serde_json::Value = serde_json::from_str(&ran.out)?;

    assert_eq!(
        value["value"]["log"],
        serde_json::json!(["w2 has uncommitted changes or unpushed commits. Not removing"]),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn a_check_wait_icebox_keeps_unsaved_work_and_marks_why() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");

    std::fs::write(world.root.join("w2/app/scratch.txt"), "unsaved")?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "wake-icebox"]),
        Opts {
            extra: &[],
            stdin: r#"{"ws":"w2","next":"carry on"}"#,
            ..Opts::default()
        },
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(ran.out.trim(), r#"{"ok":true,"value":true}"#, "{}", ran.err);
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "check-wait"
    );

    Ok(())
}

#[test]
fn a_wake_effect_without_its_workspace_answers_the_missing_field() -> Res<()> {
    let world = world("send")?;
    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "wake-deliver"]),
        Opts {
            extra: &[],
            stdin: "{}",
            ..Opts::default()
        },
    )?;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":false,"error":"the effect needs `ws`"}"#
    );

    Ok(())
}

#[test]
fn a_merged_blocker_writes_one_inbox_event_and_leaves_the_thaw_to_the_waker() -> Res<()> {
    let world = world("send")?;
    let state_file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state
        .pointer_mut("/workspaces/w2")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("no w2 record")?
        .insert(
            "iceboxed".to_owned(),
            serde_json::json!({
                "since": "2026-12-01T00:00:00.000Z",
                "blocked": {"onPr": {"slug": "o/r", "pr": 7}}
            }),
        );
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    let path = fake_gh(
        &world.root,
        r#"{"data":{"repository":{"i7":{"__typename":"PullRequest","number":7,"title":"t","state":"MERGED","url":"https://github.com/o/r/pull/7","closedAt":null,"mergedAt":null,"updatedAt":"2026-01-01T00:00:00Z","body":"","isDraft":false,"headRefName":"feat/o","baseRefName":"main","headRefOid":"abc123","mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":null,"author":{"login":"a"},"repository":{"nameWithOwner":"o/r"},"labels":{"nodes":[]},"closingIssuesReferences":{"nodes":[]},"reviewThreads":{"nodes":[]},"commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"SUCCESS"}}}]}}}}}"#,
    )?;

    for _ in 0..2 {
        drive_with(
            &world,
            None,
            &args(&["watch", "effect", "blockers"]),
            Opts {
                extra: &[("PATH", &path)],
                stdin: "{}",
                ..Opts::default()
            },
        )?;
    }
    let inbox: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/inbox/w2.json"),
    )?)?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(
        (
            inbox
                .pointer("/events")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            inbox
                .pointer("/events/0/category")
                .and_then(serde_json::Value::as_str),
        ),
        (Some(1), Some("next-stack")),
        "{inbox}"
    );
    assert!(after.pointer("/workspaces/w2/iceboxed").is_some());

    Ok(())
}

#[test]
fn a_task_for_a_removed_workspace_recreates_it_on_the_prs_branch() -> Res<()> {
    let world = world("checkout")?;
    let obd = FakeObd::serving(&["/agent/ensure/gone"])?;
    let home = world.root.join("home").to_string_lossy().into_owned();
    std::fs::create_dir_all(world.root.join("claude-config"))?;
    // the fake gh of this world first, as the checkout tests run it
    let path = format!(
        "{}:{}",
        world.root.join("bin").display(),
        std::env::var("PATH")?
    );

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "deliver"]),
        Opts {
            extra: &[
                ("PATH", path.as_str()),
                ("HOME", home.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ],
            stdin: r#"{"entry":{"repo":"app","slug":"o/app","branch":"feat/five","pr":5,"ws":"gone","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"merge conflict"}"#,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )?;

    assert!(
        ran.out.contains("recreated gone on feat/five"),
        "{} {}",
        ran.out,
        ran.err
    );
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;
    assert_eq!(
        state["workspaces"]["gone"]["repos"]["app"],
        serde_json::json!({"branch": "feat/five", "pr": 5})
    );
    assert_eq!(
        obd.typed(),
        [(
            "/agent/ensure/gone".to_owned(),
            r#"{"prompt":"merge conflict","resume":true}"#.to_owned()
        )]
    );

    Ok(())
}

#[test]
fn a_finished_check_reopens_the_agent_on_the_check_wake_role_and_leaves_a_live_one_alone() -> Res<()>
{
    let world = world("go")?;
    let obd = FakeObd::serving(&["/agent/ensure/w1"])?;
    let home = world.root.join("home").to_string_lossy().into_owned();
    let deliver = || {
        drive_with(
            &world,
            None,
            &args(&["watch", "effect", "wake-deliver"]),
            Opts {
                extra: &[
                    ("HOME", home.as_str()),
                    ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
                ],
                stdin: r#"{"ws":"w1","prompt":"done"}"#,
                obd: Some(&obd.api),
                ..Opts::default()
            },
        )
    };
    let on_the_role = (
        "/agent/ensure/w1".to_owned(),
        r#"{"prompt":"done","resume":true,"checkWake":true}"#.to_owned(),
    );
    let meta = world.root.join(".overbridge");
    let pid = std::process::id();

    let stopped = deliver()?;
    ob_pty::supervise::write_launcher(
        &meta,
        "w1",
        ob_pty::supervise::Launcher { pid, child: pid },
    )?;
    let live = deliver()?;
    let after_live = obd.typed();

    assert!(
        stopped.out.contains("reopened w1's agent"),
        "{}",
        stopped.out
    );
    assert!(live.out.contains("sent the task"), "{}", live.out);
    assert_eq!(after_live, std::slice::from_ref(&on_the_role));

    ob_pty::supervise::clear_launcher(&meta, "w1", pid);
    let ended = deliver()?;

    assert!(ended.out.contains("reopened w1's agent"), "{}", ended.out);
    assert_eq!(obd.typed(), [on_the_role.clone(), on_the_role]);

    Ok(())
}

/// Whether `inbox-wake` restarted an agent with an unread event, no waiter and a two day old idle record.
fn restarts_a_long_idle_agent(focused: bool) -> Res<bool> {
    let world = world("go")?;
    let obd = FakeObd::serving(&["/agent/ensure/w1"])?;
    let home = world.root.join("home").to_string_lossy().into_owned();
    let meta = world.root.join(".overbridge");
    let now = now_ms()?;
    let mut supervisor = std::process::Command::new("sleep").arg("60").spawn()?;
    let pid = supervisor.id();

    ob_pty::supervise::write_launcher(
        &meta,
        "w1",
        ob_pty::supervise::Launcher { pid, child: pid },
    )?;
    std::fs::create_dir_all(meta.join("agent"))?;
    std::fs::write(
        meta.join("agent/w1.json"),
        serde_json::json!({ "state": "idle", "at": now.saturating_sub(172_800_000) }).to_string(),
    )?;
    std::fs::create_dir_all(meta.join("inbox"))?;
    std::fs::write(
        meta.join("inbox/w1.json"),
        serde_json::json!({ "events": [{ "id": "a", "category": "check-result", "priority": 3,
            "atMs": now.saturating_sub(120_000), "summary": "s", "body": "b" }] })
        .to_string(),
    )?;
    if focused {
        ob_fs::gui_focus::show(&meta, Some("w1"))?;
    }

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "inbox-wake"]),
        Opts {
            extra: &[
                ("HOME", home.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ],
            stdin: r#"{"ws":"w1","restart":true}"#,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    );
    supervisor.kill()?;
    supervisor.wait()?;
    assert_eq!(ran?.code, 0);

    Ok(ob_fs::inbox::waiter_path(&meta, "w1").exists())
}

#[test]
fn a_long_idle_agent_with_no_waiter_restarts_unless_its_pane_is_focused() -> Res<()> {
    assert_eq!(
        [
            restarts_a_long_idle_agent(false)?,
            restarts_a_long_idle_agent(true)?
        ],
        [true, false]
    );

    Ok(())
}
