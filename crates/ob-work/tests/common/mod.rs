//! A root with a bare clone of `app` and workspaces u1 and u2 holding hand-made linked worktrees of it, shared by the audited-command tests.

#![allow(
    clippy::unwrap_used,
    dead_code,
    reason = "test helpers: a failure should abort the test with the error; each test file uses some of them"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_work::{Exit, Io, run};

pub(crate) struct World {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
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

    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

pub(crate) fn world() -> World {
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
    std::fs::write(
        root.join("repos.toml"),
        format!("[repos.app]\nurl = \"{}\"\n", src.display()),
    )
    .unwrap();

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
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    let ws = r#"{"created":"2026-01-01T00:00:00.000Z","repos":{"app":{}}}"#;

    std::fs::write(
        root.join(".overbridge/state.json"),
        format!(r#"{{"version":1,"workspaces":{{"u1":{ws},"u2":{ws}}}}}"#),
    )
    .unwrap();

    World { dir, root }
}

/// What one run printed.
pub(crate) struct Ran {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

/// Run `words` as the agent of workspace `name` (none: unbound) from `cwd` under the root.
pub(crate) fn drive(world: &World, name: Option<&str>, cwd: &Path, words: &[&str]) -> Ran {
    let env = Env {
        root: world.root.clone(),
        cwd: if cwd.is_absolute() {
            cwd.to_path_buf()
        } else {
            world.root.join(cwd)
        },
        name: name.map(str::to_owned),
    };
    let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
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
        &args,
        &mut Io {
            now_ms,
            out: &mut out,
            err: &mut err,
        },
    );
    let code = match exit {
        Exit::Code(code) => code,
        Exit::Fallback => -1,
    };

    Ran {
        code,
        out: String::from_utf8(out).unwrap().trim().to_owned(),
        err: String::from_utf8(err).unwrap().trim().to_owned(),
    }
}

/// The audit records of `ws`, oldest first.
pub(crate) fn audits(world: &World, ws: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(world.root.join(format!(".overbridge/history/{ws}.jsonl")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["kind"] == "audit")
        .collect()
}
