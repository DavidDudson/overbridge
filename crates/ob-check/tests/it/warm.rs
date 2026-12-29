//! `check --warm`: once per default-branch commit, and out of every check's way.

use std::path::PathBuf;
use std::time::Duration;

use ob_git::RepoSpec;
use pretty_assertions::assert_eq;

use crate::flow::Flow as _;
use crate::support::{Fixture, git};

/// A registered repo `app` with its bare clone, and a root config warming it with `command` (`ROOT` is the root).
fn warming(command: &str) -> (Fixture, PathBuf) {
    let file = Fixture::new("");
    let root = file.root();
    let origin = root.join("cq").join("app");
    git(&origin, &["branch", "-M", "main"]);
    let url = origin.to_string_lossy().into_owned();
    std::fs::write(
        root.join("repos.toml"),
        format!("[repos.app]\nurl = \"{url}\"\ndefault_branch = \"main\"\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("config.yml"),
        format!(
            "warm:\n  repos:\n    app:\n      - {}\n",
            serde_json::json!(command.replace("ROOT", &root.to_string_lossy()))
        ),
    )
    .unwrap();
    let spec = RepoSpec {
        name: "app".to_owned(),
        url,
        default_branch: Some("main".to_owned()),
    };
    ob_git::ensure_bare(&root, &spec, Duration::from_mins(1), &mut |_| {}).unwrap();

    (file, origin)
}

/// What the command of each run wrote.
fn ran(file: &Fixture) -> Vec<String> {
    std::fs::read_to_string(file.root().join("ran"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn ticket(file: &Fixture) -> String {
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();

    format!(
        r#"echo '{{"pid":{},"queuedAtMs":1}}' > {}"#,
        std::process::id(),
        queue.join("waiting.json").display()
    )
}

#[test]
fn it_runs_once_per_default_branch_commit_with_the_cache_checks_use() {
    let (file, origin) = warming("basename $NX_CACHE_DIRECTORY >> ROOT/ran");
    let warm = |file: &Fixture| file.check(&["--warm"]);

    warm(&file);
    warm(&file);
    assert_eq!(ran(&file), ["app"]);

    git(&origin, &["commit", "-q", "--allow-empty", "-m", "next"]);
    let bare = file.root().join(".bare").join("app.git");
    git(&bare, &["fetch", "-q", "origin"]);
    warm(&file);

    assert_eq!(ran(&file), ["app", "app"]);
}

#[test]
fn a_failed_build_is_not_retried_for_the_same_commit() {
    let (file, _origin) = warming("echo try >> ROOT/ran; false");

    file.check(&["--warm"]);
    file.check(&["--warm"]);

    assert_eq!(ran(&file), ["try"]);
}

#[test]
fn a_queued_check_holds_it_back_until_the_queue_is_empty() {
    let (file, _origin) = warming("echo built >> ROOT/ran");
    let queued = ticket(&file);
    assert!(
        std::process::Command::new("sh")
            .args(["-c", &queued])
            .status()
            .unwrap()
            .success()
    );

    file.check(&["--warm"]);
    assert_eq!(ran(&file), Vec::<String>::new());

    std::fs::remove_file(file.meta().join("check-queue").join("waiting.json")).unwrap();
    file.check(&["--warm"]);
    assert_eq!(ran(&file), ["built"]);
}

#[test]
fn a_check_arriving_mid_build_stops_it_and_the_commit_is_tried_again() {
    let (file, _origin) = warming("placeholder");
    let root = file.root().to_string_lossy().into_owned();
    let script = file.script(
        "build",
        &format!(
            "echo start >> ROOT/ran\nif [ ! -e ROOT/second ]; then\n{}\nsleep 600\necho finished >> ROOT/ran\nfi\n",
            ticket(&file)
        )
        .replace("ROOT", &root),
    );
    std::fs::write(
        file.root().join("config.yml"),
        format!(
            "warm:\n  repos:\n    app:\n      - sh {}\n",
            script.display()
        ),
    )
    .unwrap();

    file.check(&["--warm"]);
    assert_eq!(ran(&file), ["start"]);

    std::fs::remove_file(file.meta().join("check-queue").join("waiting.json")).unwrap();
    std::fs::write(file.root().join("second"), "").unwrap();
    file.check(&["--warm"]);
    assert_eq!(ran(&file), ["start", "start"]);
}

#[test]
fn a_term_ends_the_build_and_the_commit_is_tried_again() {
    let (file, _origin) = warming("echo $$ >> ROOT/ran; sleep 30");
    let mut warm = std::process::Command::new(env!("CARGO_BIN_EXE_check_child"))
        .args(["--warm"])
        .current_dir(file.root())
        .envs(&file.vars)
        .spawn()
        .unwrap();
    let wait_for = |done: &mut dyn FnMut() -> bool| {
        (0..400).any(|_| {
            std::thread::park_timeout(Duration::from_millis(25));
            done()
        })
    };
    assert!(wait_for(&mut || ran(&file).len() == 1));
    let term = std::process::Command::new("kill")
        .arg(warm.id().to_string())
        .status()
        .unwrap();
    assert!(term.success());

    assert!(wait_for(&mut || warm.try_wait().unwrap().is_some()));
    let build = ran(&file).remove(0);
    let alive = std::process::Command::new("kill")
        .args(["-0", &build])
        .status()
        .unwrap();
    assert!(!alive.success(), "the build outlived the warm-up");
    assert!(!file.meta().join("warm").join("app.sha").exists());
}
