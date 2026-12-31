//! `restart` against a fixture root and a stand-in server: a removed workspace comes back on its branch.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Map, Value, json};

fn run(obd: &FakeObd, world: &World, words: &[&str], extra: &[(&str, &str)]) -> Res<Ran> {
    let home = world.root.join("home").to_string_lossy().into_owned();
    let mut env = vec![
        ("HOME", home.as_str()),
        ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
    ];
    env.extend_from_slice(extra);

    drive_with(
        world,
        None,
        &words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>(),
        Opts {
            extra: &env,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

fn read(world: &World, file: &str) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge").join(file),
    )?)?)
}

fn write(world: &World, file: &str, value: &Value) -> Res<()> {
    Ok(std::fs::write(
        world.root.join(".overbridge").join(file),
        value.to_string(),
    )?)
}

fn object<'a>(value: &'a mut Value, at: &str) -> Res<&'a mut Map<String, Value>> {
    value
        .pointer_mut(at)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("no object at {at}").into())
}

/// `w1` removed, with its conversation still held; returns when it ended.
fn finished(obd: &FakeObd, world: &World) -> Res<String> {
    let removed = run(obd, world, &["rm", "w1"], &[])?;
    assert_eq!(removed.code, 0, "{}", removed.err);
    let ran_in = world.root.join("w1/app");
    let folder = world
        .root
        .join("claude-config/projects")
        .join(ob_fs::claude_project_folder(&ran_in.to_string_lossy()));
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("a.jsonl"), "{}")?;

    Ok(read(world, "outcomes/w1.json")?
        .pointer("/end/at")
        .ok_or("the record has no end")?
        .to_string())
}

fn server() -> Res<FakeObd> {
    Ok(FakeObd::serving(&[
        "/session/workspace/w1/reap",
        "/agent/ensure/w1",
    ])?)
}

fn branch_of(world: &World) -> Res<String> {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join("w1/app"))
        .args(["branch", "--show-current"])
        .output()?;

    Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

#[rstest]
#[case::kept("restartkept", None, "feat/x")]
#[case::merged("restartmerged", Some("merged"), "feat/x-2")]
fn a_finished_workspace_comes_back_under_its_name_and_resumes(
    #[case] root: &str,
    #[case] pr_state: Option<&str>,
    #[case] branch: &str,
) -> Res<()> {
    let obd = server()?;
    let world = world(&format!("rm{root}"))?;
    let at = finished(&obd, &world)?;
    if let Some(state) = pr_state {
        let mut record = read(&world, "outcomes/w1.json")?;
        object(&mut record, "/layers")?.insert(
            "app@feat/x".to_owned(),
            json!({"repo": "app", "branch": "feat/x", "pr": {"number": 3, "state": state}}),
        );
        write(&world, "outcomes/w1.json", &record)?;
    }

    let ran = run(&obd, &world, &["restart", "w1", "--at", &at], &[])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(branch_of(&world)?, branch);
    assert_eq!(
        read(&world, "state.json")?.pointer("/workspaces/w1/repos/app/branch"),
        Some(&json!(branch))
    );
    assert_eq!(
        obd.typed().pop(),
        Some((
            "/agent/ensure/w1".to_owned(),
            r#"{"prompt":"","resume":true}"#.to_owned()
        ))
    );

    Ok(())
}

#[test]
fn a_claim_held_elsewhere_is_refused_as_checkout_words_it_and_leaves_no_workspace() -> Res<()> {
    let obd = server()?;
    let world = world("rmrestartclaimed")?;
    let at = finished(&obd, &world)?;
    let mut state = read(&world, "state.json")?;
    object(&mut state, "/workspaces/w2/repos")?
        .insert("app".to_owned(), json!({"branch": "feat/x"}));
    write(&world, "state.json", &state)?;

    let ran = run(&obd, &world, &["restart", "w1", "--at", &at], &[])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.contains("is claimed by workspace w2"),
        "{}",
        ran.err
    );
    assert!(!world.root.join("w1").exists());
    assert_eq!(read(&world, "state.json")?.pointer("/workspaces/w1"), None);

    Ok(())
}

#[rstest]
#[case::an_agent("restartagent", &[("CLAUDECODE", "1")], None, "usage: overbridge restart")]
#[case::gone("restartgone", &[("CLAUDE_CONFIG_DIR", "/nonexistent")], None, "its conversation is gone")]
#[case::stale("restartstale", &[], Some("1"), "ended again since")]
fn a_restart_that_cannot_run_creates_nothing(
    #[case] root: &str,
    #[case] extra: &[(&str, &str)],
    #[case] shown: Option<&str>,
    #[case] said: &str,
) -> Res<()> {
    let obd = server()?;
    let world = world(&format!("rm{root}"))?;
    let at = finished(&obd, &world)?;

    let ran = run(
        &obd,
        &world,
        &["restart", "w1", "--at", shown.unwrap_or(&at)],
        extra,
    )?;

    assert_eq!(ran.code, 1);
    assert!(ran.err.contains(said), "{}", ran.err);
    assert!(!world.root.join("w1").exists());

    Ok(())
}
