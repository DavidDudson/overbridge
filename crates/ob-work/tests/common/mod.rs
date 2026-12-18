//! A root with a bare clone of `app` and workspaces u1 and u2 holding hand-made linked worktrees of it, shared by the audited-command tests.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) type Res<T> = Result<T, Box<dyn Error>>;

pub(crate) struct World {
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) root: PathBuf,
}

pub(crate) fn utf8(path: &Path) -> Res<&str> {
    path.to_str().ok_or_else(|| "path is not UTF-8".into())
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Res<String> {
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
        .output()?;

    if !done.status.success() {
        return Err(format!("{args:?}: {}", String::from_utf8_lossy(&done.stderr)).into());
    }

    Ok(String::from_utf8(done.stdout)?.trim().to_owned())
}

pub(crate) fn world() -> Res<World> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    let (root, src) = (base.join("root"), base.join("src"));

    std::fs::create_dir_all(src.clone())?;
    std::fs::create_dir_all(root.join(".overbridge"))?;
    std::fs::create_dir_all(root.join(".bare"))?;
    git(&src, &["init", "-q", "-b", "main"])?;
    git(&src, &["commit", "-q", "--allow-empty", "-m", "one"])?;
    git(
        &base,
        &[
            "clone",
            "-q",
            "--bare",
            utf8(&src)?,
            utf8(&root.join(".bare/app.git"))?,
        ],
    )?;
    std::fs::write(
        root.join("repos.toml"),
        format!("[repos.app]\nurl = \"{}\"\n", src.display()),
    )?;

    for name in ["u1", "u2"] {
        let tree = root.join(name).join("app");
        let gitdir = root.join(".bare/app.git/worktrees").join(name);

        std::fs::create_dir_all(&tree)?;
        std::fs::create_dir_all(&gitdir)?;
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display()))?;
        std::fs::write(
            gitdir.join("gitdir"),
            tree.join(".git").display().to_string(),
        )?;
        std::fs::write(gitdir.join("commondir"), "../..\n")?;
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/main\n")?;
    }
    let ws = r#"{"created":"2026-01-01T00:00:00.000Z","repos":{"app":{}}}"#;

    std::fs::write(
        root.join(".overbridge/state.json"),
        format!(r#"{{"version":1,"workspaces":{{"u1":{ws},"u2":{ws}}}}}"#),
    )?;

    Ok(World { _dir: dir, root })
}
