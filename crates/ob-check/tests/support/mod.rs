//! The fixture of the check flow tests: a temp root with a state file and a git worktree, and the flow run against it.

#![allow(dead_code, reason = "each test crate uses its own part")]
#![allow(unreachable_pub, reason = "a helper module of the test crates")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use ob_check::{Exit, run};
use ob_cli::Env;
use tempfile::TempDir;

/// The load and CPU gates never hold a test: the runner's own load must not matter.
const BASE_CONFIG: &str = "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n";

pub struct Fixture {
    pub dir: TempDir,
    pub vars: HashMap<String, String>,
}

pub struct Outcome {
    pub exit: Exit,
    pub log: Vec<String>,
}

impl Outcome {
    pub fn said(&self, text: &str) -> bool {
        self.log.iter().any(|line| line.contains(text))
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

impl Fixture {
    /// A workspace `cq` with one repo `app`, whose `overbridge.yml` is the base config plus `extra`.
    pub fn new(extra: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("flow").tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let app = root.join("cq").join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(
            root.join(".overbridge").join("state.json"),
            r#"{"version":1,"workspaces":{"cq":{"repos":{"app":{"branch":"main"}}}}}"#,
        )
        .unwrap();
        std::fs::write(app.join("overbridge.yml"), format!("{BASE_CONFIG}{extra}")).unwrap();
        git(&app, &["init", "-q"]);
        git(&app, &["add", "-A"]);
        git(&app, &["commit", "-q", "-m", "init"]);
        let vars = HashMap::from([
            (
                "OVERBRIDGE_ROOT".to_owned(),
                root.to_string_lossy().into_owned(),
            ),
            ("OVERBRIDGE_NAME".to_owned(), "cq".to_owned()),
            ("OVERBRIDGE_CHECK_CAPTURE".to_owned(), "1".to_owned()),
        ]);

        Self { dir, vars }
    }

    pub fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    pub fn meta(&self) -> PathBuf {
        self.root().join(".overbridge")
    }

    /// A script outside the worktree, so writing it does not change the tree a check stamps.
    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        let file = self.root().join("scripts").join(name);
        std::fs::write(&file, body).unwrap();

        file
    }

    pub fn with_var(mut self, key: &str, value: &str) -> Self {
        self.vars.insert(key.to_owned(), value.to_owned());

        self
    }

    pub fn check(&self, args: &[&str]) -> Outcome {
        let vars = self.vars.clone();
        let lookup = |kind: &str| vars.get(kind).cloned();
        let env = Env::from_vars(lookup, self.root().join("cq").join("app")).unwrap();
        let words: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
        let mut log = Vec::new();
        let mut sink = Vec::new();
        let exit = run(
            &env,
            &words,
            &lookup,
            &mut |line| log.push(line.to_owned()),
            &mut sink,
        );

        Outcome { exit, log }
    }

    /// The tickets left in the queue folder.
    pub fn tickets(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.meta().join("check-queue")) else {
            return Vec::new();
        };

        entries
            .filter_map(Result::ok)
            .map(|err| err.file_name().to_string_lossy().into_owned())
            .filter(|num| Path::new(num).extension().is_some_and(|err| err == "json"))
            .collect()
    }

    /// The history records of `cq`, oldest first.
    pub fn history(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.meta().join("history").join("cq.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// How many lines a script appended to its counter file.
    pub fn runs(&self, name: &str) -> usize {
        std::fs::read_to_string(self.root().join("scripts").join(name))
            .map_or(0, |item| item.lines().count())
    }
}

/// Wait up to ten seconds for `done`; false when it never held.
#[expect(clippy::disallowed_methods, reason = "a test waits on another process")]
pub fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..400 {
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }

    done()
}
