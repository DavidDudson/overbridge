//! Throwaway repos built with the real `git` CLI, isolated from the user's git config.

#![allow(
    unreachable_pub,
    reason = "shared test module: items are used by some test crates and not others"
)]
#![allow(dead_code, reason = "each test crate uses a subset of the helpers")]
#![allow(
    clippy::expect_used,
    reason = "fixture setup: a failure should abort the test with its message"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

#[expect(
    clippy::partial_pub_fields,
    reason = "the temp dir is held only to keep it alive"
)]
pub struct Fixture {
    _dir: TempDir,
    pub origin: PathBuf,
    pub wt: PathBuf,
}

pub fn git(cwd: &Path, args: &[&str]) -> String {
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
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

impl Fixture {
    /// A bare `origin` and a clone `wt` on `main`, both holding one pushed commit.
    pub fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let origin = dir.path().join("origin.git");
        let wt = dir.path().join("wt");
        fs::create_dir_all(&origin).expect("mkdir origin");
        git(&origin, &["init", "--bare", "--initial-branch=main", "."]);
        git(
            dir.path(),
            &["clone", "--quiet", origin.to_str().expect("utf8"), "wt"],
        );
        git(&wt, &["checkout", "-b", "main"]);
        let fixture = Self {
            _dir: dir,
            origin,
            wt,
        };
        fixture.write("a.txt", "one\n");
        fixture.commit("first");
        git(&fixture.wt, &["push", "--quiet", "-u", "origin", "main"]);

        fixture
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(&self.wt, args)
    }

    pub fn write(&self, name: &str, body: &str) {
        fs::write(self.wt.join(name), body).expect("write");
    }

    pub fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", message]);

        self.git(&["rev-parse", "HEAD"])
    }

    pub fn sha(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }
}
