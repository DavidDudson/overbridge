//! Throwaway repos built with the real `git` CLI, isolated from the user's git config.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// A bare `origin` and a clone of it, under one temp folder that is removed on drop.
#[derive(Debug)]
pub(crate) struct Fixture {
    _dir: TempDir,
    origin: PathBuf,
    wt: PathBuf,
}

/// Run `git args` in `cwd` with a fixed identity and dates; the trimmed stdout.
pub(crate) fn git(cwd: &Path, args: &[&str]) -> io::Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", "2024-01-02T03:04:05Z")
        .env("GIT_COMMITTER_DATE", "2024-01-02T03:04:05Z")
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }

    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

impl Fixture {
    /// A bare `origin` and a clone on `main`, both holding one pushed commit.
    pub(crate) fn new() -> io::Result<Self> {
        let dir = TempDir::new()?;
        let origin = dir.path().join("origin.git");
        let wt = dir.path().join("wt");
        fs::create_dir_all(&origin)?;
        git(&origin, &["init", "--bare", "--initial-branch=main", "."])?;
        let origin_text = origin
            .to_str()
            .ok_or_else(|| io::Error::other("origin path is not UTF-8"))?;
        git(dir.path(), &["clone", "--quiet", origin_text, "wt"])?;
        git(&wt, &["checkout", "-b", "main"])?;
        let fixture = Self {
            _dir: dir,
            origin,
            wt,
        };
        fixture.write("a.txt", "one\n")?;
        fixture.commit("first")?;
        fixture.git(&["push", "--quiet", "-u", "origin", "main"])?;

        Ok(fixture)
    }

    /// The bare repository the clone pushes to.
    pub(crate) fn origin(&self) -> &Path {
        &self.origin
    }

    /// The clone's working tree.
    pub(crate) fn wt(&self) -> &Path {
        &self.wt
    }

    /// Run `git args` in the clone.
    pub(crate) fn git(&self, args: &[&str]) -> io::Result<String> {
        git(&self.wt, args)
    }

    /// Write `body` to `name` in the clone.
    pub(crate) fn write(&self, name: &str, body: &str) -> io::Result<()> {
        fs::write(self.wt.join(name), body)
    }

    /// Stage everything and commit; the new commit's sha.
    pub(crate) fn commit(&self, message: &str) -> io::Result<String> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "--quiet", "-m", message])?;

        self.sha()
    }

    /// The clone's `HEAD` sha.
    pub(crate) fn sha(&self) -> io::Result<String> {
        self.git(&["rev-parse", "HEAD"])
    }
}
