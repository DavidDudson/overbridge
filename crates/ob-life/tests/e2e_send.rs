//! `send` and agent-notifying watch effects: each lands as one event in the workspace's inbox.
//!
//! obd is a fake on a private socket, so the user's sessions are untouched.

mod common;
mod fake_list;
#[expect(dead_code, reason = "this binary reads nothing typed into a session")]
mod fake_obd;

use std::path::Path;

use common::{Opts, Ran, Res, drive, drive_with, world};
use fake_list::FakeList;
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// A live launcher for `ws`, so its agent counts as running.
fn run_agent(root: &Path, ws: &str) -> Res<()> {
    let pid = std::process::id();

    ob_pty::supervise::write_launcher(
        &root.join(".overbridge"),
        ws,
        ob_pty::supervise::Launcher { pid, child: pid },
    )?;

    Ok(())
}

fn text_of(event: &serde_json::Value, key: &str) -> String {
    event
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The inbox of `w3` as (category, body).
fn inbox(root: &Path) -> Res<Vec<(String, String)>> {
    let file = root.join(".overbridge/inbox/w3.json");
    let held: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file)?)?;
    let events = held
        .get("events")
        .and_then(serde_json::Value::as_array)
        .ok_or("no events")?;

    Ok(events
        .iter()
        .map(|event| (text_of(event, "category"), text_of(event, "body")))
        .collect())
}

#[test]
fn a_message_lands_in_the_inbox_as_written_with_no_session_running() -> Res<()> {
    let world = world("send")?;
    let words = args(&["send", "w3", "/pickup #3\nthen ship"]);

    let ran = drive(&world, None, &words, &[])?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "sent to w3's inbox", "")
    );
    assert_eq!(
        inbox(&world.root)?,
        [("message".to_owned(), "/pickup #3\nthen ship".to_owned())]
    );
    assert_eq!(
        tasks(&world.root)?,
        [("ack".to_owned(), "answer: /pickup #3".to_owned())]
    );

    Ok(())
}

#[test]
fn review_comments_are_stored_as_findings_and_the_agent_gets_their_ids() -> Res<()> {
    let world = world("send")?;
    let notes = r#"[{"file":"src/a.rs","line":4,"note":"handle the empty case"}]"#;
    let words = args(&["send", "w3", "--notes", notes, "fix it."]);

    let ran = drive(&world, None, &words, &[])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    let held = std::fs::read_to_string(world.root.join(".overbridge/findings/w3.jsonl"))?;
    let finding: serde_json::Value = serde_json::from_str(held.trim())?;
    assert_eq!(
        (
            text_of(&finding, "source"),
            text_of(&finding, "file"),
            finding.get("line").and_then(serde_json::Value::as_u64),
        ),
        ("human".to_owned(), "src/a.rs".to_owned(), Some(4))
    );
    assert_eq!(
        inbox(&world.root)?,
        [(
            "message".to_owned(),
            format!(
                "fix it. Finding ids: (1) {}. Record what became of each with findings dispose.",
                text_of(&finding, "id")
            )
        )]
    );

    Ok(())
}

#[test]
fn a_comment_that_cannot_be_recorded_is_still_delivered() -> Res<()> {
    let world = world("send")?;
    std::fs::write(world.root.join(".overbridge/findings"), "not a folder")?;
    let notes = r#"[{"file":"src/a.rs","line":4,"note":"handle the empty case"}]"#;

    let ran = drive(
        &world,
        None,
        &args(&["send", "w3", "--notes", notes, "fix it."]),
        &[],
    )?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.err.contains("not recorded"), "{}", ran.err);
    assert_eq!(
        inbox(&world.root)?,
        [("message".to_owned(), "fix it.".to_owned())]
    );

    Ok(())
}

#[test]
fn a_message_reaches_the_orchestrator_which_has_no_workspace_record() -> Res<()> {
    let world = world("send")?;

    let ran = drive(&world, None, &args(&["send", "@root", "status?"]), &[])?;
    let held = std::fs::read_to_string(world.root.join(".overbridge/inbox/@root.json"))?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "sent to @root's inbox", "")
    );
    assert!(held.contains("status?"), "{held}");

    let pane_only = drive(&world, None, &args(&["send", "@prs", "status?"]), &[])?;

    assert_eq!(pane_only.code, 1, "{}", pane_only.out);

    Ok(())
}

/// The tasks of `w3` as (kind, title).
fn tasks(root: &Path) -> Res<Vec<(String, String)>> {
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        root.join(".overbridge/state.json"),
    )?)?;

    Ok(state
        .pointer("/workspaces/w3/tasks")
        .and_then(serde_json::Value::as_array)
        .map_or_default(|tasks| {
            tasks
                .iter()
                .map(|task| (text_of(task, "kind"), text_of(task, "title")))
                .collect()
        }))
}

fn effect(world: &common::World, kind: &str, input: &str) -> Res<Ran> {
    drive_with(
        world,
        None,
        &args(&["watch", "effect", kind]),
        Opts {
            stdin: input,
            ..Opts::default()
        },
    )
}

#[test]
fn the_nudge_effect_puts_the_prompt_in_the_inbox_and_answers_true() -> Res<()> {
    let world = world("send")?;

    let ran = effect(&world, "nudge", r#"{"ws":"w3","prompt":"CI is green"}"#)?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, r#"{"ok":true,"value":true}"#, "")
    );
    assert_eq!(
        inbox(&world.root)?,
        [("info".to_owned(), "CI is green".to_owned())]
    );

    Ok(())
}

#[test]
fn a_nudge_opens_the_task_of_its_cause() -> Res<()> {
    let world = world("send")?;

    effect(
        &world,
        "nudge",
        r#"{"ws":"w3","prompt":"fix it","causes":[{"kind":"ci","repo":"o/r","pr":7}]}"#,
    )?;

    assert_eq!(
        tasks(&world.root)?,
        [("ci".to_owned(), "fix CI on o/r#7".to_owned())]
    );

    Ok(())
}

#[test]
fn an_effect_that_fails_answers_its_error_on_stdout() -> Res<()> {
    let world = world("send")?;

    let no_ws = effect(&world, "nudge", "{}")?;

    assert_eq!(
        (no_ws.code, no_ws.out.as_str()),
        (0, r#"{"ok":false,"error":"the effect needs `ws`"}"#)
    );

    Ok(())
}

#[test]
fn the_remove_effect_answers_a_refusal_as_its_value() -> Res<()> {
    let world = world("send")?;
    let ran = effect(&world, "remove", r#"{"ws":"@prs"}"#)?;
    let reply: serde_json::Value = serde_json::from_str(&ran.out)?;

    assert_eq!(
        (ran.code, reply["ok"].as_bool(), reply["value"].is_string()),
        (0, Some(true), true),
        "{}",
        ran.out
    );

    Ok(())
}

#[test]
fn the_deliver_effect_puts_the_task_in_a_live_agents_inbox() -> Res<()> {
    let world = world("send")?;
    let obd = FakeObd::serving(&[])?;
    run_agent(&world.root, "w3")?;
    let input = r#"{"entry":{"repo":"r","slug":"o/r","branch":"b","pr":7,"ws":"w3","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix CI"}"#;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "deliver"]),
        Opts {
            stdin: input,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, r#"{"ok":true,"value":"sent the task to claude in w3"}"#)
    );
    assert_eq!(
        inbox(&world.root)?,
        [("review-feedback".to_owned(), "fix CI".to_owned())]
    );

    Ok(())
}

/// Set `path` of `root` to `value`, adding the objects on the way when they are missing.
fn set_at(root: &mut serde_json::Value, path: &[&str], value: serde_json::Value) {
    let mut at = root;

    for key in path {
        let Some(fields) = at.as_object_mut() else {
            return;
        };

        at = fields
            .entry((*key).to_owned())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    }
    *at = value;
}

/// `w3` watches PR 7 of `o/r` on `feat/w`, its agent idle, and the PR conflicts on the @prs list.
fn watched_conflict(root: &Path) -> Res<FakeList> {
    let meta = root.join(".overbridge");
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    set_at(
        &mut state,
        &["workspaces", "w3", "repos", "app", "branch"],
        "feat/w".into(),
    );
    set_at(
        &mut state,
        &["watching"],
        serde_json::json!({"o/r#7": {
            "repo": "app", "slug": "o/r", "branch": "feat/w", "pr": 7, "ws": "w3",
            "since": "2026-01-01T00:00:00.000Z", "noticedAt": "2026-01-01T00:00:00.000Z"
        }}),
    );
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    std::fs::write(
        meta.join("agent/w3.json"),
        r#"{"state":"idle","at":9999999999999}"#,
    )?;
    let list = r#"{"at":1,"rows":[{"repo":"o/r","number":7,"url":"https://github.com/o/r/pull/7","title":"t","draft":false,"merged":false,"mergeable":"CONFLICTING","head":"abc"}]}"#;

    Ok(FakeList::start("prs", list.to_owned())?)
}

#[test]
fn a_wake_sends_the_conflict_task_and_marks_it_fired() -> Res<()> {
    let world = world("send")?;
    run_agent(&world.root, "w3")?;
    let list = watched_conflict(&world.root)?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "wake", "o/r#7"]),
        Opts {
            obd: Some(&list.api),
            ..Opts::default()
        },
    )?;
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "o/r#7: sent the task to claude in w3", "")
    );
    let sent = inbox(&world.root)?;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].1.starts_with("/merge-main (")
            && sent[0]
                .1
                .contains("merge conflict on https://github.com/o/r/pull/7"),
        "{sent:?}"
    );
    assert_eq!(state["watching"]["o/r#7"]["fired"]["conflict"], "abc");
    assert_eq!(state["watching"]["o/r#7"]["firedFor"], "merge conflict");
    assert_eq!(state["watchPid"], serde_json::Value::Null);

    Ok(())
}

#[test]
fn a_conflict_that_auto_syncs_wakes_no_agent() -> Res<()> {
    let world = world("send")?;
    let obd = FakeObd::serving(&[])?;
    let worktree = world.root.join("w3/app");
    std::fs::create_dir_all(&worktree)?;

    for words in [
        &["init", "-q", "-b", "feat/w"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "c",
            "--allow-empty",
        ],
    ] {
        let ran = std::process::Command::new("git")
            .args(words)
            .current_dir(&worktree)
            .status()?;
        assert!(ran.success(), "git {words:?}");
    }
    set_repo(&world.root)?;
    std::fs::write(world.root.join("config.yml"), "watch:\n  auto-sync: true\n")?;
    // stands in for `sync-main --auto`, which sync_main.rs tests against real git
    let ran_in = world.root.join("ran");
    let stub = world.root.join("stub");
    std::fs::write(
        &stub,
        format!(
            "echo \"$(pwd) $*\" > {}\necho '{{\"status\":\"merged\",\"pushed\":true}}'\n",
            ran_in.display()
        ),
    )?;
    let own = format!("sh {}", stub.display());
    let input = r#"{"entry":{"repo":"app","slug":"o/r","branch":"feat/w","pr":7,"ws":"w3","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"/merge-main","causes":[{"kind":"conflict","repo":"o/r","pr":7}]}"#;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "deliver"]),
        Opts {
            extra: &[("OVERBRIDGE_SELF", &own)],
            stdin: input,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, r#"{"ok":true,"value":"merged w3 with no agent"}"#)
    );
    assert_eq!(
        std::fs::read_to_string(ran_in)?,
        format!("{} sync-main --auto\n", worktree.display())
    );
    // nothing was ever sent, so the inbox file does not exist
    assert!(!world.root.join(".overbridge/inbox/w3.json").exists());

    Ok(())
}

/// Give `w3` the repo `app` on `feat/w`.
fn set_repo(root: &Path) -> Res<()> {
    let state_file = root.join(".overbridge/state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    set_at(
        &mut state,
        &["workspaces", "w3", "repos", "app", "branch"],
        "feat/w".into(),
    );
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;

    Ok(())
}
