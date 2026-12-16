//! `repo unlock` over a real bare repo and linked worktrees on disk: what the TypeScript command printed (the files in
//! `tests/golden`, ages and the root normalised) and what it does to the lock file and the workspace's history.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers: a failure should abort the test with the error"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();

    assert!(
        done.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

/// A root with a bare clone of `app` and workspaces u1 and u2 holding hand-made linked worktrees of it.
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (root, src) = (base.join("root"), base.join("src"));

    std::fs::create_dir_all(src.clone()).unwrap();
    std::fs::create_dir_all(root.join(".overbridge")).unwrap();
    std::fs::create_dir_all(root.join(".bare")).unwrap();
    git(&src, &["init", "-q", "-b", "main"]);
    git(&src, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(
        &base,
        &[
            "clone",
            "-q",
            "--bare",
            src.to_str().unwrap(),
            root.join(".bare/app.git").to_str().unwrap(),
        ],
    );

    for name in ["u1", "u2"] {
        let tree = root.join(name).join("app");
        let gitdir = root.join(".bare/app.git/worktrees").join(name);

        std::fs::create_dir_all(&tree).unwrap();
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        std::fs::write(
            gitdir.join("gitdir"),
            tree.join(".git").display().to_string(),
        )
        .unwrap();
    }
    let ws = r#"{"created":"2026-01-01T00:00:00.000Z","repos":{"app":{}}}"#;

    std::fs::write(
        root.join(".overbridge/state.json"),
        format!(r#"{{"version":1,"workspaces":{{"u1":{ws},"u2":{ws}}}}}"#),
    )
    .unwrap();

    World { _dir: dir, root }
}

fn lock_path(world: &World) -> PathBuf {
    world.root.join(".bare/app.git/worktrees/u1/index.lock")
}

/// A lock file last touched `seconds` ago.
fn lock_aged(world: &World, seconds: u64) {
    let file = std::fs::File::create(lock_path(world)).unwrap();

    file.set_modified(SystemTime::now() - Duration::from_secs(seconds))
        .unwrap();
}

/// What `repo <args>` prints (stderr then stdout, the root and ages normalised) after its exit code, as the golden files hold it.
fn shown(world: &World, name: Option<&str>, cwd: &str, args: &[&str]) -> String {
    let env = Env {
        root: world.root.clone(),
        cwd: world.root.join(cwd),
        name: name.map(str::to_owned),
    };
    let mut words = vec!["repo".to_owned()];

    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let now_ms = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let exit = run(
        &env,
        &words,
        &mut Io {
            now_ms,
            out: &mut out,
            err: &mut err,
        },
    );
    let Exit::Code(code) = exit else {
        return "fallback".to_owned();
    };
    let text = format!(
        "{}{}",
        String::from_utf8(err).unwrap(),
        String::from_utf8(out).unwrap()
    );
    let text = text.replace(world.root.to_str().unwrap(), "<ROOT>");
    format!("code: {code}\n{}\n", blur_ages(&text).trim_end())
}

/// Every `<digits>s old` as `Ns old`: the age of a lock depends on the clock.
fn blur_ages(text: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();

    for (index, ch) in text.char_indices() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            continue;
        }
        let aged = ch == 's'
            && text
                .get(index..)
                .is_some_and(|rest| rest.starts_with("s old"));

        out.push_str(if aged && !digits.is_empty() {
            "N"
        } else {
            &digits
        });
        digits.clear();
        out.push(ch);
    }
    out.push_str(&digits);
    out
}

/// (golden, bound workspace, folder under the root, arguments, lock age in seconds)
type Case<'a> = (
    &'a str,
    Option<&'a str>,
    &'a str,
    &'a [&'a str],
    Option<u64>,
);

fn want(file: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(file),
    )
    .unwrap()
}

#[test]
fn refusals_and_usage_print_what_typescript_printed() {
    let cases: [Case<'_>; 8] = [
        ("young", Some("u1"), "u1/app", &["unlock"], Some(5)),
        ("none", Some("u1"), "u1/app", &["unlock"], None),
        (
            "notrepo",
            Some("u1"),
            "u1/app",
            &["unlock", "nope"],
            Some(120),
        ),
        (
            "usage",
            Some("u1"),
            "u1/app",
            &["unlock", "app", "/etc/passwd"],
            None,
        ),
        ("option", Some("u1"), "u1/app", &["unlock", "--bogus"], None),
        ("bound", Some("u1"), "u2/app", &["unlock"], None),
        ("outside", None, ".", &["unlock"], None),
        ("repousage", Some("u1"), "u1/app", &[], None),
    ];

    for (golden, name, cwd, args, age) in cases {
        let world = world();

        if let Some(seconds) = age {
            lock_aged(&world, seconds);
        }

        assert_eq!(
            shown(&world, name, cwd, args),
            want(&format!("repo-unlock-{golden}.txt")),
            "{golden}"
        );
        assert_eq!(
            lock_path(&world).exists(),
            age.is_some(),
            "{golden}: a refusal leaves the lock alone"
        );
    }
}

#[test]
fn an_old_lock_is_removed_and_the_run_is_audited() {
    let world = world();

    lock_aged(&world, 120);
    assert_eq!(
        shown(&world, Some("u1"), "u1/app", &["unlock"]),
        want("repo-unlock-ok.txt")
    );
    assert!(!lock_path(&world).exists());

    let history = std::fs::read_to_string(world.root.join(".overbridge/history/u1.jsonl")).unwrap();
    let record: serde_json::Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();

    assert_eq!(
        (
            record["kind"].as_str(),
            record["action"].as_str(),
            record["target"].as_str(),
            record["ok"].as_bool()
        ),
        (
            Some("audit"),
            Some("repo-unlock"),
            Some("app/index.lock"),
            Some(true)
        )
    );
}

#[test]
fn a_refused_run_is_audited_with_the_reason() {
    let world = world();

    lock_aged(&world, 5);
    shown(&world, Some("u1"), "u1/app", &["unlock"]);
    let history = std::fs::read_to_string(world.root.join(".overbridge/history/u1.jsonl")).unwrap();
    let record: serde_json::Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();

    assert_eq!(record["ok"].as_bool(), Some(false));
    assert!(
        record["detail"]
            .as_str()
            .unwrap()
            .contains("a git may still be running")
    );
}

#[test]
fn a_live_git_in_the_worktree_blocks_the_unlock() {
    let world = world();
    let mut child = Command::new("git")
        .args(["cat-file", "--batch"])
        .current_dir(world.root.join("u1/app"))
        .env("GIT_DIR", world.root.join(".bare/app.git"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();

    lock_aged(&world, 120);
    let printed = shown(&world, Some("u1"), "u1/app", &["unlock"]);

    child.kill().unwrap();
    child.wait().unwrap();

    assert!(
        printed.contains("git is running in this worktree (pid "),
        "{printed}"
    );
    assert!(lock_path(&world).exists());
}
