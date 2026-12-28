//! `start` over a real bare clone, fixture root, fake `gh` and tmux: new and existing workspaces, re-bind, `--task`, `--stack`, refused-claim rollback.

mod common;
mod exe;
mod tmux;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};
use tmux::{Server, args};

/// A program for the panes to run in place of overbridge, so none exits and takes its tab with it.
fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    exe::write(&path, "#!/bin/sh\nexec sleep 60\n")?;

    Ok(path.to_string_lossy().into_owned())
}

fn session(server: &Server) -> Res<()> {
    let made = server.tmux(&[
        "new-session",
        "-d",
        "-s",
        "ob",
        "-n",
        "@root",
        "-x",
        "200",
        "-y",
        "50",
        "cat",
    ]);

    if made.ok {
        Ok(())
    } else {
        Err(format!("tmux could not start: {}", made.stderr).into())
    }
}

fn start(world: &World, server: &Server, bound: Option<&str>, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let own = fake_self(world)?;
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["start"];
    all.extend_from_slice(words);

    drive(
        world,
        bound,
        &args(&all),
        &server.client("ob"),
        &[
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", "/nonexistent"),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("OVERBRIDGE_PACKAGE", package.as_str()),
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
            ("PATH", path.as_str()),
        ],
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn active(server: &Server) -> String {
    server
        .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
        .stdout
        .trim()
        .to_owned()
}

#[rstest]
#[case::no_window("", 1, false)]
#[case::window_by_default("[gui]\ndefault = true\n", 0, true)]
fn a_start_with_no_session_needs_the_window_to_be_the_default(
    #[case] gui: &str,
    #[case] code: i32,
    #[case] claimed: bool,
) -> Res<()> {
    let server = Server::start("start-headless");
    let world = world("start")?;
    let repos = world.root.join("repos.toml");
    std::fs::write(&repos, std::fs::read_to_string(&repos)? + gui)?;
    let root = world.root.to_string_lossy().into_owned();
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let ran = drive(
        &world,
        None,
        &args(&["start", "app", "5"]),
        &server.client_with("ob", false, None),
        &[("PATH", path.as_str())],
    )?;

    assert_eq!(ran.code, code, "{}", ran.err);
    assert_eq!(world.root.join("gh-app-5").exists(), claimed);
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5"].is_object(),
        claimed
    );

    Ok(())
}

#[test]
fn a_new_item_gets_a_workspace_a_claimed_branch_and_a_background_tab() -> Res<()> {
    let server = Server::start("start-new");
    session(&server)?;
    let world = world("start")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "gh-app-5"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing"}})
    );
    assert!(world.root.join("gh-app-5/app/.git").exists());
    assert_eq!(windows(&server), ["@root", "gh-app-5"]);
    assert_eq!(active(&server), "@root");

    Ok(())
}

#[test]
fn an_item_with_a_workspace_gets_its_tab_focused() -> Res<()> {
    let server = Server::start("start-focus");
    session(&server)?;
    let world = world("startheld")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "w9"), "{}", ran.err);
    assert!(ran.err.contains("5 is in w9"), "{}", ran.err);
    assert_eq!(windows(&server), ["@root", "w9"]);
    assert_eq!(active(&server), "w9");

    Ok(())
}

#[test]
fn here_rebinds_a_task_branch_in_place_carrying_its_work() -> Res<()> {
    let server = Server::start("start-rebind");
    session(&server)?;
    let world = world("startrebind")?;
    let tree = world.root.join("w9/app");

    let ran = start(&world, &server, Some("w9"), &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "w9"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["w9"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing", "reboundFrom": {"branch": "task/spike"}}})
    );
    assert!(tree.join("wip.txt").is_file());
    let log = std::process::Command::new("git")
        .arg("-C")
        .arg(&tree)
        .args(["log", "--format=%s", "-n", "1"])
        .output()?;
    assert_eq!(String::from_utf8(log.stdout)?.trim(), "spike");
    assert!(tree.join("spike.txt").is_file());
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_refused_claim_leaves_no_workspace_behind() -> Res<()> {
    let server = Server::start("start-rollback");
    session(&server)?;
    let world = world("startremoving")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.contains(
            "overbridge: app 5-fix-the-thing (or its stack or issue) is claimed by workspace w9"
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["gh-app-5"].is_null());
    assert!(!world.root.join("gh-app-5").exists());
    // a creation that was undone does not use the name up
    let used = std::fs::read_to_string(world.root.join(".overbridge/ws-names"))?;
    assert!(!used.lines().any(|name| name == "gh-app-5"), "{used}");
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_task_gets_a_workspace_on_its_own_branch_and_a_background_tab() -> Res<()> {
    let server = Server::start("start-task");
    session(&server)?;
    let world = world("start")?;

    let ran = start(
        &world,
        &server,
        None,
        &["app", "--task", "spike", "--prompt", "file the ticket"],
    )?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "spike"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["spike"]["repos"],
        json!({"app": {"branch": "task/spike"}})
    );
    assert!(world.root.join("spike/app/.git").exists());
    assert_eq!(windows(&server), ["@root", "spike"]);
    assert_eq!(active(&server), "@root");

    let again = start(
        &world,
        &server,
        None,
        &["app", "--task", "spike", "--prompt", "again"],
    )?;

    assert_eq!(
        (again.code, again.out.as_str()),
        (0, "spike"),
        "{}",
        again.err
    );
    assert!(again.err.contains("spike already exists"), "{}", again.err);
    assert_eq!(active(&server), "spike");

    Ok(())
}

/// Run `git branch` with `words` on the fixture's bare clone.
fn branch(world: &World, words: &[&str]) -> Res<()> {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .arg("branch")
        .args(words)
        .status()?;
    assert!(ran.success(), "git branch {words:?}");

    Ok(())
}

fn remove(world: &World, server: &Server, name: &str) -> Res<()> {
    let ran = drive(
        world,
        None,
        &args(&["rm", name, "--force"]),
        &server.client("ob"),
        &[],
    )?;
    assert_eq!(ran.code, 0, "{}", ran.err);

    Ok(())
}

const SPIKE: [&str; 5] = ["app", "--task", "spike", "--prompt", "x"];

#[test]
fn a_leftover_branch_gives_the_task_a_suffixed_name_it_keeps() -> Res<()> {
    let server = Server::start("start-task-leftover");
    session(&server)?;
    // `task/spike` is a branch here, and no workspace claims it any more
    let world = world("startconflict")?;
    branch(&world, &["task/spike", "main"])?;

    let first = start(&world, &server, None, &SPIKE)?;
    let held = first.out.clone();
    assert!(held.starts_with("spike-"), "{held}: {}", first.err);
    assert_eq!(
        state(&world)?["workspaces"][held.as_str()]["repos"],
        json!({"app": {"branch": format!("task/{held}")}})
    );
    // the leftover goes away while the workspace lives: the task is still in it
    branch(&world, &["-D", "task/spike"])?;
    let again = start(&world, &server, None, &SPIKE)?;
    assert_eq!(again.out, held, "{}", again.err);

    Ok(())
}

#[test]
fn a_removed_workspace_gives_the_task_a_new_name() -> Res<()> {
    let server = Server::start("start-task-removed");
    session(&server)?;
    let world = world("start")?;

    let first = start(&world, &server, None, &SPIKE)?;
    assert_eq!(first.out, "spike", "{}", first.err);
    remove(&world, &server, "spike")?;
    let second = start(&world, &server, None, &SPIKE)?;
    assert!(second.out.starts_with("spike-"), "{}", second.err);

    Ok(())
}

#[test]
fn a_task_branch_held_elsewhere_leaves_no_workspace_behind() -> Res<()> {
    let server = Server::start("start-task-rollback");
    session(&server)?;
    let world = world("startclaimed")?;

    let ran = start(
        &world,
        &server,
        None,
        &["app", "--task", "spike", "--prompt", "x"],
    )?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.ends_with(
            "overbridge: app task/spike (or its stack or issue) is claimed by workspace w9"
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["spike"].is_null());
    assert!(!world.root.join("spike").exists());
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

/// What `git` prints for `args` in `dir`, or none when it fails.
fn git(dir: &std::path::Path, args: &[&str]) -> Res<Option<String>> {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;

    Ok(ran
        .status
        .success()
        .then(|| String::from_utf8_lossy(&ran.stdout).trim().to_owned()))
}

#[test]
fn a_stack_gets_one_workspace_on_its_bottom_branch_with_every_layer() -> Res<()> {
    let server = Server::start("start-stack");
    session(&server)?;
    let world = world("start")?;
    let tree = world.root.join("gh-app-5-stack/app");

    let ran = start(&world, &server, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, "gh-app-5-stack"),
        "{}",
        ran.err
    );
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5-stack"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing"}})
    );
    assert_eq!(
        git(&tree, &["branch", "--show-current"])?.as_deref(),
        Some("5-fix-the-thing")
    );
    assert!(git(&tree, &["rev-parse", "--verify", "6-add-more-things"])?.is_some());
    let catalog = std::fs::read_to_string(world.root.join(".bare/app.git/gh-stack"))?;
    assert_eq!(
        serde_json::from_str::<Value>(&catalog)?["stacks"][0]["branches"],
        json!([{"branch": "5-fix-the-thing"}, {"branch": "6-add-more-things"}])
    );
    assert_eq!(windows(&server), ["@root", "gh-app-5-stack"]);
    assert_eq!(active(&server), "@root");

    Ok(())
}

#[test]
fn a_stack_that_cannot_be_built_leaves_no_workspace_stack_or_new_branch() -> Res<()> {
    let server = Server::start("start-stack-undo");
    session(&server)?;
    let world = world("startstackfail")?;
    let bare = world.root.join(".bare/app.git");

    let ran = start(&world, &server, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err
            .contains("`gh stack init 5-fix-the-thing 6-add-more-things` failed"),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["gh-app-5-stack"].is_null());
    assert!(!world.root.join("gh-app-5-stack").exists());
    assert!(!bare.join("gh-stack").exists());

    for branch in ["5-fix-the-thing", "6-add-more-things"] {
        let found = git(
            &bare,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        )?;
        assert_eq!(found, None, "{branch} was left behind");
    }
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_failed_stack_keeps_a_layer_branch_that_already_existed() -> Res<()> {
    let server = Server::start("start-stack-keep");
    session(&server)?;
    let world = world("startstackfail")?;
    let bare = world.root.join(".bare/app.git");
    let made = git(&bare, &["branch", "6-add-more-things", "HEAD"])?;
    assert!(made.is_some());
    let before = git(&bare, &["rev-parse", "refs/heads/6-add-more-things"])?;
    assert!(before.is_some());

    let ran = start(&world, &server, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(ran.code, 1, "{}", ran.err);
    assert_eq!(
        git(&bare, &["rev-parse", "refs/heads/6-add-more-things"])?,
        before
    );
    assert_eq!(
        git(
            &bare,
            &["rev-parse", "--verify", "refs/heads/5-fix-the-thing"]
        )?,
        None
    );

    Ok(())
}
