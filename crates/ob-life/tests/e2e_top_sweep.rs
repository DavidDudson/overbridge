//! `top sweep` on the fixture root: merged clean workspace starts removing, unsaved one is marked and kept,
//! cleanup mark finishes its workspace, vanished blocker surfaces once.
//!
//! Fresh caches, so no GitHub reads.

mod common;
mod exe;
mod fake_top;

use std::time::{SystemTime, UNIX_EPOCH};

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use fake_top::FakeTop;
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// A multiplexer with no session: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn now_ms() -> Res<u64> {
    Ok(u64::try_from(
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
    )?)
}

fn state_path(world: &World) -> std::path::PathBuf {
    world.root.join(".overbridge/state.json")
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        state_path(world),
    )?)?)
}

fn edit_state(world: &World, change: impl FnOnce(&mut Value)) -> Res<()> {
    let mut doc = state(world)?;
    change(&mut doc);
    std::fs::write(state_path(world), serde_json::to_string_pretty(&doc)?)?;

    Ok(())
}

fn head(world: &World, ws: &str) -> Res<String> {
    let found = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join(ws).join("app"))
        .args(["rev-parse", "HEAD"])
        .output()?;

    Ok(String::from_utf8(found.stdout)?.trim().to_owned())
}

/// Give w2's worktree a remote-tracking ref, so its one commit counts as pushed.
fn pushed(world: &World) -> Res<()> {
    let made = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join("w2/app"))
        .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
        .output()?;

    if made.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&made.stderr).into_owned().into())
    }
}

/// Set `path` of `root` to `value`, adding the objects on the way when they are missing.
fn set_at(root: &mut Value, path: &[&str], value: Value) {
    let mut at = root;

    for key in path {
        let Some(fields) = at.as_object_mut() else {
            return;
        };

        at = fields
            .entry((*key).to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
    }
    *at = value;
}

/// w1 has a PR (number 5) whose cache, written now, says it merged at w1's HEAD.
fn merged_w1(world: &World) -> Res<()> {
    let sha = head(world, "w1")?;

    edit_state(world, |doc| {
        set_at(doc, &["workspaces", "w1", "repos", "app", "pr"], json!(5));
    })?;
    let top = world.root.join(".overbridge/top");
    std::fs::create_dir_all(&top)?;
    std::fs::write(
        top.join("w1.json"),
        json!({ "links": [], "at": now_ms()?, "merged": { "app": sha }, "branches": { "app": "feat/x" } })
            .to_string(),
    )?;

    Ok(())
}

fn sweep(world: &World) -> Res<Ran> {
    sweep_in(world, &[])
}

fn sweep_in(world: &World, extra: &[(&str, &str)]) -> Res<Ran> {
    let own = world.root.join("fake-ob");
    exe::write(&own, "#!/bin/sh\nexit 0\n")?;
    let own = own.to_string_lossy().into_owned();
    let mux = Client::new(NoTmux, Options::default());

    let obd = FakeTop::serving(world.root.join(".overbridge/top"))?;

    drive_with(
        world,
        None,
        &["top".to_owned(), "sweep".to_owned()],
        &mux,
        Opts {
            extra: &[&[("OVERBRIDGE_SELF", own.as_str())], extra].concat(),
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

const FAKE_GH: &str = r#"#!/bin/sh
echo "$*" >> "${0%/*}/gh.log"
case "$1 $2" in
  "pr view") echo '{"mergedAt":"2026-01-02T00:00:00Z"}' ;;
  "run list") echo '[{"databaseId":11,"event":"pull_request","status":"in_progress","createdAt":"2026-01-01T00:00:00Z"},{"databaseId":12,"event":"pull_request","status":"queued","createdAt":"2026-01-02T00:00:01Z"}]' ;;
esac
"#;

fn sweep_with_gh(world: &World) -> Res<(Ran, String)> {
    let bin = world.root.join("bin");
    std::fs::create_dir_all(&bin)?;
    exe::write(&bin.join("gh"), FAKE_GH)?;
    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"https://github.com/o/r\"\n",
    )?;
    let path = format!("{}:{}", bin.display(), std::env::var("PATH")?);
    let ran = sweep_in(world, &[("PATH", path.as_str())])?;
    let log = std::fs::read_to_string(bin.join("gh.log")).unwrap_or_default();

    Ok((ran, log))
}

fn queue_check(world: &World, queued_at_ms: u64) -> Res<std::process::Child> {
    let owner = std::process::Command::new("sleep").arg("60").spawn()?;
    let queue = world.root.join(".overbridge/check-queue");
    std::fs::create_dir_all(&queue)?;
    std::fs::write(
        queue.join(format!("{queued_at_ms:015}-{}.json", owner.id())),
        json!({ "pid": owner.id(), "ws": "w1", "queuedAtMs": queued_at_ms }).to_string(),
    )?;

    Ok(owner)
}

#[test]
fn a_fresh_merge_cancels_checks_and_older_runs_once() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    let mut owner = queue_check(&world, 1)?;
    let mut follow_up = queue_check(&world, now_ms()?)?;
    let reaper = std::thread::spawn(move || owner.wait());

    let (ran, first) = sweep_with_gh(&world)?;
    let (_again, second) = sweep_with_gh(&world)?;

    let ended = reaper.join().map_err(|_panic| "wait panicked")??;
    assert!(!ended.success());
    let spared = follow_up.try_wait()?;
    follow_up.kill()?;
    follow_up.wait()?;
    assert_eq!(spared, None);
    assert!(
        ran.err.contains("w1 merged: stopped 1 check(s)"),
        "{}",
        ran.err
    );
    assert!(first.contains("run cancel 11 -R o/r"), "{first}");
    assert!(!first.contains("run cancel 12"), "{first}");
    assert_eq!(second, first);

    Ok(())
}

#[rstest::rstest]
#[case::on_a_stack(r#"{"schemaVersion":1,"stacks":[{"trunk":{"branch":"main"},"branches":[{"branch":"feat/x"}]}]}"#)]
#[case::unreadable_catalog("not json")]
fn a_merged_workspace_that_may_be_stacked_is_left_running(#[case] catalog: &str) -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    std::fs::write(world.root.join(".bare/app.git/gh-stack"), catalog)?;
    let mut owner = queue_check(&world, 1)?;

    let (_ran, log) = sweep_with_gh(&world)?;

    let ended = owner.try_wait()?;
    owner.kill()?;
    owner.wait()?;
    assert_eq!(ended, None);
    assert_eq!(log, "");

    Ok(())
}

/// The automation log as (trigger, action, workspace).
fn logged(world: &World) -> Vec<(String, String, Option<String>)> {
    let meta = world.root.join(".overbridge");

    ob_cli::automation_log(&world.root, &meta)
        .page(&ob_automation::Query::default())
        .entries
        .into_iter()
        .map(|entry| (entry.trigger, entry.action, entry.workspace))
        .collect()
}

fn entry(trigger: &str, action: &str, ws: Option<&str>) -> (String, String, Option<String>) {
    (trigger.to_owned(), action.to_owned(), ws.map(str::to_owned))
}

#[test]
fn a_keep_tick_that_removes_a_workspace_or_does_nothing_says_so() -> Res<()> {
    let world = world("")?;
    let mux = Client::new(NoTmux, Options::default());

    drive(
        &world,
        None,
        &["keep".to_owned(), "tick".to_owned()],
        &mux,
        &[],
    )?;

    assert!(logged(&world).iter().any(|(trigger, ..)| trigger == "keep"));

    Ok(())
}

#[test]
fn a_merged_clean_workspace_starts_removing_and_a_marked_one_follows() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    pushed(&world)?;

    let ran = sweep(&world)?;
    let after = state(&world)?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out, "");
    assert!(
        ran.err.contains("removing w1: every PR has merged"),
        "{}",
        ran.err
    );
    assert!(
        ran.err.contains("removing w2: marked ready for cleanup"),
        "{}",
        ran.err
    );
    assert_eq!(
        after["workspaces"]["w1"]["removing"]["cause"],
        json!("merged")
    );
    assert_eq!(
        after["workspaces"]["w2"]["removing"]["cause"],
        json!("cleanup")
    );
    assert_eq!(after["workspaces"]["w1"].get("removalBlocked"), None);
    let found = logged(&world);
    for ws in ["w1", "w2"] {
        assert!(
            found.contains(&entry("sweep", "remove", Some(ws))),
            "{found:?}"
        );
    }

    Ok(())
}

#[test]
fn a_merged_workspace_iceboxed_on_a_check_is_thawed_and_removed() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    edit_state(&world, |doc| {
        set_at(
            doc,
            &["workspaces", "w1", "iceboxed"],
            json!({ "since": "2026-01-01T00:00:00Z", "reason": "check-wait" }),
        );
    })?;

    let ran = sweep(&world)?;
    let after = state(&world)?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(after["workspaces"]["w1"].get("iceboxed"), None);
    assert_eq!(
        after["workspaces"]["w1"]["removing"]["cause"],
        json!("merged")
    );

    Ok(())
}

#[test]
fn a_check_wait_whose_removal_does_not_start_stays_iceboxed() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    pushed(&world)?;
    let mark = json!({ "since": "2026-01-01T00:00:00Z", "reason": "check-wait" });
    edit_state(&world, |doc| {
        set_at(doc, &["workspaces", "w1", "iceboxed"], mark.clone());
    })?;
    let mux = Client::new(NoTmux, Options::default());

    let ran = drive(
        &world,
        None,
        &["top".to_owned(), "sweep".to_owned()],
        &mux,
        &[("OVERBRIDGE_SELF", "true")],
    )?;
    let after = state(&world)?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(after["workspaces"]["w1"].get("removing"), None);
    assert_eq!(after["workspaces"]["w1"]["iceboxed"], mark);
    assert_eq!(after["workspaces"]["w1"].get("markedForRemoval"), None);

    Ok(())
}

#[test]
fn a_merge_only_a_leftover_file_reports_removes_nothing_without_a_server() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    pushed(&world)?;
    let mux = Client::new(NoTmux, Options::default());

    let ran = drive(
        &world,
        None,
        &["top".to_owned(), "sweep".to_owned()],
        &mux,
        &[("OVERBRIDGE_SELF", "true")],
    )?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(state(&world)?["workspaces"]["w1"].get("removing"), None);

    Ok(())
}

/// Write w1's agent state and turn summary, as the hooks do.
fn agent_at(world: &World, state: &str, edits: u32) -> Res<()> {
    let agent = world.root.join(".overbridge/agent");
    std::fs::create_dir_all(&agent)?;
    std::fs::write(
        agent.join("w1.json"),
        json!({ "state": state, "at": now_ms()? }).to_string(),
    )?;
    std::fs::write(
        agent.join("w1.turn.json"),
        json!({ "edits": edits }).to_string(),
    )?;

    Ok(())
}

#[test]
fn a_merged_workspace_mid_turn_with_edits_is_kept() -> Res<()> {
    for (state, edits, removed) in [("busy", 2, false), ("busy", 0, true), ("done", 2, true)] {
        let world = world("")?;
        merged_w1(&world)?;
        agent_at(&world, state, edits)?;

        let ran = sweep(&world)?;
        let after = self::state(&world)?;

        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(
            after["workspaces"]["w1"].get("removing").is_some(),
            removed,
            "{state} with {edits} edits"
        );
    }

    Ok(())
}

#[test]
fn unsaved_work_is_marked_and_kept_until_it_is_gone() -> Res<()> {
    let world = world("")?;
    merged_w1(&world)?;
    let scratch = world.root.join("w1/app/notes.txt");
    std::fs::write(&scratch, "unsaved")?;

    let first = sweep(&world)?;
    let held = state(&world)?;

    assert_eq!(first.code, 0, "{}", first.err);
    assert_eq!(
        held["workspaces"]["w1"]["removalBlocked"],
        json!("merged-unsaved")
    );
    assert_eq!(held["workspaces"]["w1"].get("removing"), None);

    std::fs::remove_file(&scratch)?;
    let second = sweep(&world)?;
    let freed = state(&world)?;

    assert_eq!(second.code, 0, "{}", second.err);
    assert_eq!(freed["workspaces"]["w1"].get("removalBlocked"), None);
    assert_eq!(
        freed["workspaces"]["w1"]["removing"]["cause"],
        json!("merged")
    );

    Ok(())
}

#[test]
fn a_blocker_that_vanished_is_surfaced_once() -> Res<()> {
    let world = world("")?;
    edit_state(&world, |doc| {
        doc["workspaces"]["w1"]["iceboxed"] = json!({
            "since": "2026-01-01T00:00:00.000Z",
            "reason": "blocked",
            "blocked": { "on": { "ws": "w9" } },
        });
    })?;

    let first = sweep(&world)?;
    let mark = state(&world)?["workspaces"]["w1"]["iceboxed"]["blocked"]["gone"].clone();

    assert_eq!(first.code, 0, "{}", first.err);
    assert_eq!(mark["why"], json!("w9 is gone and no merge was recorded"));
    assert!(
        first
            .err
            .contains("w1 stays iceboxed: w9 is gone and no merge was recorded"),
        "{}",
        first.err
    );

    let second = sweep(&world)?;

    assert!(!second.err.contains("w1 stays iceboxed"), "{}", second.err);
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["iceboxed"]["blocked"]["gone"],
        mark
    );

    Ok(())
}
