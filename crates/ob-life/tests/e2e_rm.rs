//! `rm` with real tmux, worktrees and process: tab closes, worktrees and state go, workspace processes stop,
//! and a refusal or failure leaves what it reports.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Child, Command, Stdio};

use common::{Ran, Res, World, drive, world};
use ob_life::{RemoveError, RemoveIo, remove_workspace};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

fn session(server: &Server, tabs: &[&str]) -> Res<()> {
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

    if !made.ok {
        return Err(format!("tmux could not start: {}", made.stderr).into());
    }

    for tab in tabs {
        let opened = server.tmux(&["new-window", "-d", "-t", "ob", "-n", tab, "cat"]);

        assert!(opened.ok, "{}", opened.stderr);
    }

    Ok(())
}

fn run(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    drive(world, None, &args(words), &server.client("ob"), &[])
}

fn workspaces(world: &World) -> Res<Vec<String>> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    let mut names: Vec<String> = state
        .get("workspaces")
        .and_then(Value::as_object)
        .map_or_default(|listed| listed.keys().cloned().collect());
    names.sort();

    Ok(names)
}

fn local_branches(world: &World) -> Res<Vec<String>> {
    let listed = Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .args(["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .output()?;

    Ok(String::from_utf8(listed.stdout)?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn registered(world: &World) -> Res<String> {
    let listed = Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .args(["worktree", "list", "--porcelain"])
        .output()?;

    Ok(String::from_utf8(listed.stdout)?)
}

/// A process that runs as workspace `ws` of `world`, as the agent's apps do.
fn running_as(world: &World, ws: &str) -> Res<Child> {
    Ok(Command::new("sleep")
        .arg("300")
        .env("OVERBRIDGE_ROOT", &world.root)
        .env("OVERBRIDGE_NAME", ws)
        .stdin(Stdio::null())
        .spawn()?)
}

/// What the removal of `w1` leaves of it: no branch, no state, no tab, no folder and no registered worktree.
fn assert_w1_is_gone(server: &Server, world: &World) -> Res<()> {
    assert!(
        !local_branches(world)?.contains(&"feat/x".to_owned()),
        "the removed workspace's branch is deleted with it"
    );
    assert_eq!(workspaces(world)?, ["w2", "w6"]);
    assert_eq!(windows(server), ["@root", "w2"]);
    assert!(!world.root.join("w1").exists(), "the folder is gone");
    assert!(
        !registered(world)?.contains("/w1/app"),
        "git no longer lists the worktree"
    );

    Ok(())
}

#[test]
fn a_removed_workspace_loses_its_tab_worktree_and_state_and_what_ran_in_it() -> Res<()> {
    let server = Server::start("rm-all");
    session(&server, &["w1", "w2"])?;
    let world = world("rm")?;
    let mut app = running_as(&world, "w1")?;
    let mut other = running_as(&world, "w2")?;

    let got = run(&server, &world, &["rm", "w1"])?;

    assert_eq!(
        (got.code, got.err.contains("removed w1")),
        (0, true),
        "{}",
        got.err
    );
    assert_eq!(got.out, "", "rm prints nothing on stdout");
    assert!(got.err.contains("stopped 1 process of w1 ("), "{}", got.err);
    assert_eq!(app.wait()?.signal(), Some(15));
    assert!(
        got.err
            .contains("deleted branch feat/x of app (pushed, was "),
        "{}",
        got.err
    );
    assert_w1_is_gone(&server, &world)?;
    assert!(
        other.try_wait()?.is_none(),
        "another workspace's process keeps running"
    );
    other.kill()?;
    other.wait()?;

    Ok(())
}

#[test]
fn uncommitted_work_stops_the_removal_until_it_is_forced() -> Res<()> {
    let server = Server::start("rm-dirty");
    session(&server, &["w1"])?;
    let world = world("rmdirty")?;

    let refused = run(&server, &world, &["rm", "w1"])?;

    assert_eq!(refused.code, 1);
    assert_eq!(
        refused.err,
        "overbridge: w1 has uncommitted changes in: app (use --force to discard)"
    );
    assert_eq!(windows(&server), ["@root", "w1"]);
    assert!(
        world.root.join("w1/app/dirty.txt").exists(),
        "the refused removal kept the file"
    );

    let history = world.root.join(".overbridge/history");
    std::fs::create_dir_all(&history)?;
    std::fs::write(history.join("w1.jsonl"), "")?;

    let forced = run(&server, &world, &["rm", "-f", "w1"])?;
    assert!(
        std::fs::read_to_string(history.join("w1.jsonl"))?.contains(r#""kind":"removed""#),
        "the removal ends the lifecycle timing"
    );

    assert_eq!(forced.code, 0, "{}", forced.err);
    assert!(
        !world.root.join("w1").exists(),
        "the forced removal deleted the folder"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_worktree_git_will_not_remove_leaves_the_rest_gone_and_says_so() -> Res<()> {
    let server = Server::start("rm-partial");
    session(&server, &["w5"])?;
    let world = world("rmpartial")?;

    let got = run(&server, &world, &["rm", "w5"])?;

    assert_eq!(got.code, 1);
    assert!(
        got.err.starts_with("overbridge: w5 is partly removed (the app worktrees are gone, its tab, agent and processes stopped). Cause: removing the lib worktree failed:"),
        "{}",
        got.err
    );
    assert!(
        !world.root.join("w5/app").exists(),
        "the first worktree went"
    );
    assert!(world.root.join("w5/lib").exists(), "the locked one stayed");
    assert!(
        workspaces(&world)?.contains(&"w5".to_owned()),
        "state still lists it"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn the_library_entry_words_a_refusal_as_an_error_and_removes_an_orphan() -> Res<()> {
    let server = Server::start("rm-lib");
    session(&server, &[])?;
    let dirty = world("rmdirty")?;
    let orphan = world("rmorphan")?;
    let env = |world: &World| ob_cli::Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: None,
    };
    let client = server.client("ob");
    let var = |_name: &str| None;
    let mut err = Vec::new();
    let mut io = RemoveIo {
        err: &mut err,
        mux: &client,
        var: &var,
        obd: None,
    };

    assert_eq!(
        remove_workspace(&env(&dirty), "w1", false, &mut io),
        Err(RemoveError::Failed(
            "w1 has uncommitted changes in: app (use --force to discard)".to_owned()
        ))
    );
    assert_eq!(
        remove_workspace(&env(&orphan), "w9", false, &mut io),
        Ok(())
    );
    assert!(
        !orphan.root.join("w9").exists(),
        "the orphan folder is gone"
    );
    assert!(
        String::from_utf8(err)?.contains("removed orphan w9 (worktrees: app)"),
        "the log names it"
    );

    Ok(())
}

/// Whether the user running the tests reads and removes whatever its permission bits refuse (root does).
fn bypasses_permissions() -> bool {
    let Ok(probe) = tempfile::tempdir() else {
        return true;
    };

    drop(std::fs::set_permissions(
        probe.path(),
        std::fs::Permissions::from_mode(0o000),
    ));
    let open = std::fs::read_dir(probe.path()).is_ok();
    drop(std::fs::set_permissions(
        probe.path(),
        std::fs::Permissions::from_mode(0o755),
    ));

    open
}

fn chmod(path: &std::path::Path, mode: u32) -> Res<()> {
    Ok(std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(mode),
    )?)
}

#[test]
fn a_force_cluster_is_the_force_flag() -> Res<()> {
    let server = Server::start("rm-ff");
    session(&server, &["w1"])?;
    let world = world("rmdirty")?;

    let got = run(&server, &world, &["rm", "w1", "-ff"])?;

    assert_eq!(got.code, 0, "{}", got.err);
    assert!(!world.root.join("w1").exists());

    Ok(())
}

#[test]
fn an_invalid_life_config_refuses_before_anything_is_stopped() -> Res<()> {
    let server = Server::start("rm-badcfg");
    session(&server, &["w1"])?;
    let world = world("rm")?;
    let mut app = running_as(&world, "w1")?;
    let file = world.root.join("config.yml");
    let mut config = std::fs::read_to_string(&file).unwrap_or_default();

    config.push_str("\nlife:\n  remove:\n    git-timeouts: 1s\n");
    std::fs::write(&file, config)?;

    let got = run(&server, &world, &["rm", "w1"])?;

    assert_eq!(got.code, 1, "{}", got.err);
    assert!(
        got.err.starts_with("overbridge: ") && got.err.contains("Nothing was removed"),
        "{}",
        got.err
    );
    assert!(app.try_wait()?.is_none(), "the process was not stopped");
    assert_eq!(windows(&server), ["@root", "w1"]);
    assert!(workspaces(&world)?.contains(&"w1".to_owned()));
    assert!(world.root.join("w1").exists());
    app.kill()?;
    app.wait()?;

    Ok(())
}

#[test]
fn an_orphan_folder_that_cannot_be_listed_refuses_before_a_process_is_stopped() -> Res<()> {
    if bypasses_permissions() {
        return Ok(());
    }
    let server = Server::start("rm-orphan-unreadable");
    session(&server, &[])?;
    let world = world("rmorphan")?;
    let mut app = running_as(&world, "w9")?;
    let folder = world.root.join("w9");

    std::fs::write(folder.join("notes.txt"), "keep")?;
    chmod(&folder, 0o311)?;
    let got = run(&server, &world, &["rm", "w9"]);
    chmod(&folder, 0o755)?;
    let got = got?;

    assert_eq!(got.code, 1, "{}", got.err);
    assert!(
        got.err.starts_with("overbridge: cannot read "),
        "{}",
        got.err
    );
    assert!(app.try_wait()?.is_none(), "the process was not stopped");
    assert!(folder.join("notes.txt").exists());
    app.kill()?;
    app.wait()?;

    Ok(())
}

#[test]
fn a_file_that_cannot_be_deleted_fails_the_removal_and_keeps_the_state() -> Res<()> {
    if bypasses_permissions() {
        return Ok(());
    }
    let server = Server::start("rm-stuck");
    session(&server, &["w1"])?;
    let world = world("rm")?;
    let top = world.root.join(".overbridge/top");

    chmod(&top, 0o555)?;
    let got = run(&server, &world, &["rm", "w1"]);
    chmod(&top, 0o755)?;
    let got = got?;

    assert_eq!(got.code, 1, "{}", got.err);
    assert!(
        got.err.contains("overbridge: could not remove ") && got.err.contains("top/w1.json"),
        "{}",
        got.err
    );
    assert!(
        workspaces(&world)?.contains(&"w1".to_owned()),
        "state still lists the workspace"
    );

    Ok(())
}

fn git(dir: &std::path::Path, words: &[&str]) -> Res<String> {
    let ran = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(words)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()?;
    assert!(
        ran.status.success(),
        "git {words:?}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );

    Ok(String::from_utf8(ran.stdout)?.trim().to_owned())
}

/// The clone's `origin`: the repository `world.sh` made beside the root.
fn origin(world: &World, suffix: &str) -> std::path::PathBuf {
    let mut path = world.root.clone().into_os_string();
    path.push(suffix);

    path.into()
}

fn identity(world: &World, repo: &str) -> Res<()> {
    let bare = world.root.join(format!(".bare/{repo}.git"));
    git(&bare, &["config", "user.name", "t"])?;
    git(&bare, &["config", "user.email", "t@t"])?;

    Ok(())
}

/// The digest `GET /view/local/<ws>` would list now.
fn listed_digest(world: &World, ws: &str) -> Res<String> {
    let claims = ob_ws::local_claims(&world.root.join(".overbridge"), ws).ok_or("no workspace")?;
    let found = ob_ws::snapshots(&ob_ws::SystemLocalGit, &world.root.join(ws), &claims);

    Ok(ob_ws::digest(&found))
}

fn backups(remote: &std::path::Path) -> Res<Vec<String>> {
    Ok(git(
        remote,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/backup",
        ],
    )?
    .lines()
    .map(str::to_owned)
    .collect())
}

/// `w1` with one unpushed commit, an edit of it, an untracked file and a stash.
fn with_local_work(world: &World) -> Res<()> {
    let wt = world.root.join("w1/app");
    identity(world, "app")?;
    std::fs::write(wt.join("kept.txt"), "one\n")?;
    git(&wt, &["add", "kept.txt"])?;
    git(&wt, &["commit", "-q", "-m", "local"])?;
    std::fs::write(wt.join("kept.txt"), "stashed\n")?;
    git(&wt, &["stash", "push", "-q", "-m", "set aside"])?;
    std::fs::write(wt.join("kept.txt"), "two\n")?;
    std::fs::write(wt.join("new.txt"), "new\n")?;

    Ok(())
}

#[test]
fn a_backup_holds_the_commit_the_edit_and_the_new_file_and_the_workspace_goes() -> Res<()> {
    let server = Server::start("rm-backup");
    session(&server, &["w1", "w2"])?;
    let world = world("rm")?;
    with_local_work(&world)?;
    let seen = listed_digest(&world, "w1")?;

    let got = run(&server, &world, &["rm", "w1", "--backup", &seen])?;

    assert_eq!(got.code, 0, "{}", got.err);
    let remote = origin(&world, ".src");
    let branches = backups(&remote)?;
    let [branch] = branches.as_slice() else {
        return Err(format!("one backup branch, got {branches:?}").into());
    };
    assert!(branch.starts_with("backup/w1/"), "{branch}");
    assert!(
        got.err.contains(&format!("backed up app: {branch}")),
        "{}",
        got.err
    );
    assert_eq!(
        git(&remote, &["show", &format!("{branch}:kept.txt")])?,
        "two"
    );
    assert_eq!(
        git(&remote, &["show", &format!("{branch}:new.txt")])?,
        "new"
    );
    assert_eq!(
        git(&remote, &["show", &format!("{branch}~1:kept.txt")])?,
        "one"
    );
    assert!(!world.root.join("w1").exists());
    assert_eq!(windows(&server), ["@root", "w2"]);

    Ok(())
}

#[test]
fn a_rejected_push_removes_nothing() -> Res<()> {
    let server = Server::start("rm-backup-reject");
    session(&server, &["w5"])?;
    let world = world("rmmulti")?;
    identity(&world, "app")?;
    identity(&world, "lib")?;
    std::fs::write(world.root.join("w5/app/a.txt"), "a")?;
    std::fs::write(world.root.join("w5/lib/b.txt"), "b")?;
    let hook = origin(&world, ".lib.src").join(".git/hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\necho closed >&2\nexit 1\n")?;
    chmod(&hook, 0o755)?;
    let seen = listed_digest(&world, "w5")?;

    let got = run(&server, &world, &["rm", "w5", "--backup", &seen])?;

    assert_eq!(got.code, 1, "{}", got.err);
    assert!(
        got.err.contains("backing up w5/lib failed: ")
            && got
                .err
                .contains("Nothing was removed (already pushed: app: backup/w5/"),
        "{}",
        got.err
    );
    assert!(world.root.join("w5/app/a.txt").exists());
    assert!(world.root.join("w5/lib/b.txt").exists());
    assert!(workspaces(&world)?.contains(&"w5".to_owned()));
    assert_eq!(windows(&server), ["@root", "w5"]);

    Ok(())
}

#[rstest::rstest]
#[case::stale_digest("rm", "", Some("0000"), "changed since they were listed")]
#[case::admin("rm", "admin", None, "an admin workspace")]
#[case::review("rm", "review", None, "a review workspace")]
#[case::iceboxed("rm", "iceboxed", None, "is iceboxed")]
#[case::blocked("rm", "nested", None, "w1/app cannot be backed up")]
#[case::claim_added("rm", "claim-added", None, "changed after the backup")]
#[case::failing_hook("rmhookfail", "", None, "pre-remove")]
#[case::changed_after_the_push("rm", "late-hook", None, "changed after the backup")]
fn a_refused_backup_keeps_the_worktree(
    #[case] variant: &str,
    #[case] setup: &str,
    #[case] digest: Option<&str>,
    #[case] why: &str,
) -> Res<()> {
    let server = Server::start(&format!("rm-backup-{variant}-{setup}"));
    session(&server, &["w1"])?;
    let world = world(variant)?;
    with_local_work(&world)?;

    if setup == "nested" {
        git(&world.root.join("w1/app"), &["init", "-q", "inner"])?;
        std::fs::write(world.root.join("w1/app/inner/f"), "x")?;
    } else if setup == "claim-added" {
        let root = world.root.display();
        let state = format!("{root}/.overbridge/state.json");
        std::fs::write(
            world.root.join("config.yml"),
            format!(
                "defaults:\n  hooks:\n    pre-remove:\n      - 'git init -q {root}/w1/extra && jq .workspaces.w1.repos.extra={{}} {state} > {state}.new && mv {state}.new {state}'\n"
            ),
        )?;
    } else if setup == "late-hook" {
        std::fs::write(
            world.root.join("config.yml"),
            "defaults:\n  hooks:\n    pre-remove:\n      - 'echo late > late.txt'\n",
        )?;
    } else if !setup.is_empty() {
        let file = world.root.join(".overbridge/state.json");
        let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        state["workspaces"]["w1"][setup] = serde_json::json!({});
        std::fs::write(&file, state.to_string())?;
    }
    let seen = match digest {
        Some(given) => given.to_owned(),
        None => listed_digest(&world, "w1")?,
    };

    let got = run(&server, &world, &["rm", "w1", "--backup", &seen])?;

    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains(why), "{}", got.err);
    assert_eq!(
        std::fs::read_to_string(world.root.join("w1/app/new.txt"))?,
        "new\n"
    );
    assert!(workspaces(&world)?.contains(&"w1".to_owned()));

    Ok(())
}
