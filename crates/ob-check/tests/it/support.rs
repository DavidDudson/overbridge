//! The fixture of the check flow tests: a temp root with a state file and a git worktree, and the flow run against it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// The load and CPU gates never hold a test: the runner's own load must not matter.
const BASE_CONFIG: &str = "check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\n";

pub(crate) struct Fixture {
    pub(crate) dir: TempDir,
    pub(crate) vars: HashMap<String, String>,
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
    pub(crate) fn new(extra: &str) -> Self {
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

    pub(crate) fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    pub(crate) fn meta(&self) -> PathBuf {
        self.root().join(".overbridge")
    }

    /// A script outside the worktree, so writing it does not change the tree a check stamps.
    pub(crate) fn script(&self, name: &str, body: &str) -> PathBuf {
        let file = self.root().join("scripts").join(name);
        std::fs::write(&file, body).unwrap();

        file
    }

    /// The tickets left in the queue folder.
    pub(crate) fn tickets(&self) -> Vec<String> {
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
    pub(crate) fn history(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.meta().join("history").join("cq.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}
