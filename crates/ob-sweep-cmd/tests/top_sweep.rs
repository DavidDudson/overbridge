//! `top sweep` over real git worktrees and a fake `gh` that records the commands handed to the TypeScript CLI.

#![cfg(test)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use ob_cli::Env;
use ob_cli::prlist_refresh::{Done, Gh};
use ob_cli::refresh::Exit;
use ob_sweep_cmd::run_with;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

/// Records every command; none answers a `gh` read, so a refresh would find nothing (every cache here is fresh).
#[derive(Default)]
struct Recorder {
    cmds: Mutex<Vec<String>>,
}

impl Gh for Recorder {
    fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
        self.cmds.lock().unwrap().push(cmd.join(" "));

        Some(Done {
            ok: true,
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn var(&self, _key: &str) -> Option<String> {
        None
    }

    fn now(&self) -> i64 {
        0
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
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
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn now_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// One workspace `ws` on `feat/ws` with a pushed commit, claimed with PR 1 (or none).
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    wt: PathBuf,
    head: String,
}

impl World {
    fn new(pr: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("root");
        let wt = root.join("ws/app");
        let origin = dir.path().join("origin.git");

        std::fs::create_dir_all(&wt).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "--bare"]);
        git(&wt, &["init", "-q", "-b", "feat/ws"]);
        git(&wt, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "work"]);
        git(&wt, &["push", "-q", "-u", "origin", "feat/ws"]);
        let head = git(&wt, &["rev-parse", "HEAD"]);
        let claim = if pr {
            json!({ "branch": "feat/ws", "pr": 1 })
        } else {
            json!({ "branch": "feat/ws" })
        };
        let world = Self {
            _dir: dir,
            root,
            wt,
            head,
        };

        world.put(
            "state.json",
            &json!({ "version": 1, "workspaces": { "ws": { "created": "x", "repos": { "app": claim } } } }),
        );

        world
    }

    fn put(&self, rel: &str, value: &Value) {
        let path = self.root.join(".overbridge").join(rel);

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value.to_string()).unwrap();
    }

    fn merged(&self, head: &str) {
        self.put(
            "top/ws.json",
            &json!({ "links": [], "at": now_ms(), "branches": { "app": "feat/ws" }, "merged": { "app": head } }),
        );
    }

    fn agent(&self, state: &str, edits: u64) {
        self.put("agent/ws.json", &json!({ "state": state, "at": now_ms() }));
        self.put(
            "agent/ws.turn.json",
            &json!({ "startedAt": 1, "edits": edits }),
        );
    }

    fn mark(&self, head: &str) {
        let mut state: Value = serde_json::from_str(
            &std::fs::read_to_string(self.root.join(".overbridge/state.json")).unwrap(),
        )
        .unwrap();

        state["workspaces"]["ws"]["cleanup"] =
            json!({ "reason": "done", "at": "x", "heads": { "app": head } });
        self.put("state.json", &state);
    }

    /// The sweep's exit, the commands it handed to the TypeScript CLI, its log, and the unsaved-work mark it left.
    fn sweep(&self) -> (Exit, Vec<String>, Vec<String>, Option<String>) {
        let env = Env {
            cwd: self.root.clone(),
            root: self.root.clone(),
            name: None,
        };
        let gh = Recorder::default();
        let mut logged = Vec::new();
        let exit = run_with(&env, &[], &gh, &mut |line| logged.push(line.to_owned()));
        let state: Value = serde_json::from_str(
            &std::fs::read_to_string(self.root.join(".overbridge/state.json")).unwrap(),
        )
        .unwrap();
        let blocked = state["workspaces"]["ws"]["removalBlocked"]
            .as_str()
            .map(str::to_owned);

        (exit, gh.cmds.into_inner().unwrap(), logged, blocked)
    }
}

const RESOLVE: &str = "overbridge top resolve-blocked";
const REMOVE_MERGED: &str = "overbridge rm ws --begin --cause merged --landing if-focused";
const REMOVE_MARKED: &str = "overbridge rm ws --begin --cause cleanup --landing if-focused";

#[rstest]
#[case::clean_and_idle("idle", 0, "clean", false, Some(REMOVE_MERGED), None)]
#[case::no_agent_record("", 0, "clean", false, Some(REMOVE_MERGED), None)]
#[case::dirty_tree("idle", 0, "dirty", false, None, Some("merged-unsaved"))]
#[case::commit_past_the_pr_head("idle", 0, "past", false, None, Some("merged-unsaved"))]
#[case::stash_on_the_branch("busy", 0, "stash", false, None, Some("merged-unsaved"))]
#[case::busy_agent_editing("busy", 3, "clean", false, None, None)]
#[case::busy_agent_only_watching("busy", 0, "clean", false, Some(REMOVE_MERGED), None)]
#[case::finished_turn_with_edits("done", 5, "clean", false, Some(REMOVE_MERGED), None)]
#[case::open_proposal("idle", 0, "clean", true, None, None)]
fn the_merged_sweep_decides_from_git_and_the_agent(
    #[case] agent: &str,
    #[case] edits: u64,
    #[case] tree: &str,
    #[case] proposal: bool,
    #[case] removal: Option<&str>,
    #[case] blocked: Option<&str>,
) {
    let world = World::new(true);

    world.merged(&world.head);
    if !agent.is_empty() {
        world.agent(agent, edits);
    }
    match tree {
        "dirty" => std::fs::write(world.wt.join("scratch.txt"), "x").unwrap(),
        "past" => {
            git(&world.wt, &["commit", "-q", "--allow-empty", "-m", "late"]);
        }
        "stash" => {
            std::fs::write(world.wt.join("scratch.txt"), "x").unwrap();
            git(&world.wt, &["add", "scratch.txt"]);
            git(&world.wt, &["stash", "push", "-q"]);
        }
        _ => {}
    }
    if proposal {
        world.put(
            "propose/ws.json",
            &json!({ "v": 1, "proposals": [{ "id": 1, "dir": "d", "file": "f", "kind": "docs", "why": "w", "diff": "", "status": "pending", "rev": 1 }] }),
        );
    }
    let (exit, cmds, logged, mark) = world.sweep();
    let mut want: Vec<String> = vec![RESOLVE.to_owned()];

    want.extend(removal.map(str::to_owned));
    assert_eq!(
        (exit, cmds, logged.len(), mark.as_deref()),
        (Exit::Code(0), want, usize::from(removal.is_some()), blocked)
    );
}

#[rstest]
#[case::live_mark("same", true, Some(REMOVE_MARKED))]
#[case::a_later_commit_makes_it_stale("later", true, None)]
#[case::unsaved_work("same", false, None)]
fn a_cleanup_mark_finishes_a_workspace_with_no_pr(
    #[case] heads: &str,
    #[case] clean: bool,
    #[case] removal: Option<&str>,
) {
    let world = World::new(false);
    let marked = world.head.clone();

    if heads == "later" {
        git(&world.wt, &["commit", "-q", "--allow-empty", "-m", "later"]);
        git(&world.wt, &["push", "-q"]);
    }
    if !clean {
        std::fs::write(world.wt.join("scratch.txt"), "x").unwrap();
    }
    world.mark(&marked);
    let (exit, cmds, ..) = world.sweep();
    let mut want: Vec<String> = vec![RESOLVE.to_owned()];

    want.extend(removal.map(str::to_owned));
    assert_eq!((exit, cmds), (Exit::Code(0), want));
}

#[test]
fn a_workspace_whose_state_cannot_be_read_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("root");
    let env = Env {
        cwd: root.clone(),
        root,
        name: None,
    };
    let gh = Recorder::default();
    let mut logged = Vec::new();

    assert_eq!(
        run_with(&env, &[], &gh, &mut |line| logged.push(line.to_owned())),
        Exit::Code(1)
    );
    assert_eq!((gh.cmds.into_inner().unwrap().len(), logged.len()), (0, 1));
}
