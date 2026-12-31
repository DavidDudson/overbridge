//! The orchestrator's safe-removal shortcut.
//!
//! `overbridge rm <workspace>` (Bash command or `rm` tool, never forced) skips Claude's permission prompt for a workspace whose agent
//! marked it ready for cleanup with nothing uncommitted or unpushed.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use ob_gitrun::Git;
use ob_proto::state_view::{self, StateError, Workspaces};
use ob_shellview::split_command;
use regress::Regex;
use serde_json::{Map, Value};

use crate::ship_ask::mark_live;

pub const RM_TOOL: &str = "mcp__overbridge__rm";

static NAME: LazyLock<Regex> =
    LazyLock::new(|| ob_shellview::js::re(r"^[A-Za-z0-9][A-Za-z0-9._-]*$", ""));

fn is_name(text: &str) -> bool {
    NAME.find(text).is_some()
}

/// Only exactly `overbridge rm <name>` (or `ws rm <name>`): one simple command, no flags, no variable prefix.
#[must_use]
pub fn target_of_command(command: &str) -> Option<String> {
    let segments = split_command(command).ok()?;
    let [words] = segments.as_slice() else {
        return None;
    };

    match words.as_slice() {
        [program, sub, name]
            if matches!(program.as_str(), "overbridge" | "ws") && sub == "rm" && is_name(name) =>
        {
            Some(name.clone())
        }
        _ => None,
    }
}

/// A call with `force` names none.
#[must_use]
pub fn target_of_tool(tool: &str, input: Option<&Map<String, Value>>) -> Option<String> {
    let input = input.filter(|_| tool == RM_TOOL)?;
    let workspace = input.get("workspace").and_then(Value::as_str)?;
    let others = input.keys().any(|key| key != "workspace" && key != "force");
    let forced = input
        .get("force")
        .is_some_and(|forced_value| *forced_value != Value::Bool(false));

    (!others && !forced && is_name(workspace)).then(|| workspace.to_owned())
}

fn present(workspace: &Map<String, Value>, key: &str) -> bool {
    workspace
        .get(key)
        .is_some_and(|value| !value.is_null() && *value != Value::Bool(false))
}

const GIT_LIMIT: Duration = Duration::from_secs(10);

fn git(wt: &Path, args: &[&str]) -> Option<String> {
    let out = Git::at(wt)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .run(GIT_LIMIT)
        .ok()?
        .trimmed();

    out.ok.then_some(out.stdout)
}

/// Any git error counts as unsaved.
fn unsaved(root: &Path, ws: &str, repos: &Map<String, Value>) -> Vec<String> {
    repos
        .keys()
        .filter(|repo| {
            let wt = root.join(ws).join(repo);

            wt.exists()
                && (git(&wt, &["status", "--porcelain"]).is_none_or(|text| !text.is_empty())
                    || git(&wt, &["rev-list", "--count", "HEAD", "--not", "--remotes"])
                        .is_none_or(|text| text != "0"))
        })
        .cloned()
        .collect()
}

/// `pending` or `changed`; a file that is not a batch holds none.
fn open_proposals(meta: &Path, ws: &str) -> usize {
    let Ok(text) = std::fs::read_to_string(meta.join("propose").join(format!("{ws}.json"))) else {
        return 0;
    };
    let Ok(Value::Object(batch)) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    let Some(list) = batch
        .get("proposals")
        .and_then(Value::as_array)
        .filter(|_| batch.get("v") == Some(&Value::from(1)))
    else {
        return 0;
    };
    let kinds = [
        "rules", "docs", "markdown", "comments", "code", "other", "reply",
    ];
    let text_of = |params: &Value, key: &str| params.get(key).is_some_and(Value::is_string);
    let num_of = |params: &Value, key: &str| params.get(key).is_some_and(Value::is_number);

    list.iter()
        .filter(|params| {
            params.is_object()
                && num_of(params, "id")
                && num_of(params, "rev")
                && ["dir", "file", "why", "diff"]
                    .iter()
                    .all(|key| text_of(params, key))
                && params
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|key| kinds.contains(&key))
                && matches!(
                    params.get("status").and_then(Value::as_str),
                    Some("pending" | "changed")
                )
        })
        .count()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// `state.json` could not be read.
    #[error("{0}")]
    State(String),
    #[error("no workspace named {0}")]
    Unknown(String),
    #[error("an admin workspace is removed by the user")]
    Admin,
    #[error("a review environment is removed by the user")]
    Review,
    #[error("it is already being removed")]
    Removing,
    /// No live cleanup mark.
    #[error("it is not marked ready for cleanup, or a commit, push or PR since cleared the mark")]
    NotMarked,
    #[error("it has unsaved work in {0}")]
    Unsaved(String),
    #[error("{} proposal{} still wait on the user", .0, if *.0 == 1 { "" } else { "s" })]
    Proposals(usize),
}

/// A mark is live while every repo it names is still at the recorded commit with no PR.
#[must_use]
pub fn marked(root: &Path, ws: &str, workspace: &Map<String, Value>) -> bool {
    let heads = workspace
        .get("cleanup")
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object);
    let repos = workspace.get("repos").and_then(Value::as_object);

    heads
        .zip(repos)
        .is_some_and(|(heads, repos)| mark_live(heads, repos, root, ws))
}

/// Judged from `<meta>/state.json` and git.
///
/// # Errors
///
/// Returns the reason removing `ws` still needs the prompt: no such workspace, or it is not marked ready for cleanup,
/// or it has uncommitted or unpushed work.
pub fn verdict(root: &Path, meta: &Path, ws: &str) -> Result<(), Refusal> {
    let damaged = |fault: StateError| Refusal::State(fault.to_string());
    let state = state_view::read(std::fs::read_to_string(meta.join("state.json")))
        .map_err(damaged)?
        .ok_or_else(|| Refusal::Unknown(ws.to_owned()))?;
    let record = Workspaces::of(&state)
        .and_then(|all| all.record(ws))
        .map_err(damaged)?
        .ok_or_else(|| Refusal::Unknown(ws.to_owned()))?;
    record.claims().map_err(damaged)?;
    let workspace = record.fields();
    let repos = workspace
        .get("repos")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if present(workspace, "admin") {
        return Err(Refusal::Admin);
    }

    if present(workspace, "review") {
        return Err(Refusal::Review);
    }

    if present(workspace, "removing") {
        return Err(Refusal::Removing);
    }

    if !marked(root, ws, workspace) {
        return Err(Refusal::NotMarked);
    }

    let unsaved = unsaved(root, ws, &repos);

    if !unsaved.is_empty() {
        return Err(Refusal::Unsaved(unsaved.join(", ")));
    }

    match open_proposals(meta, ws) {
        0 => Ok(()),
        count => Err(Refusal::Proposals(count)),
    }
}

/// Read by Claude's `PreToolUse` hook to skip the permission prompt.
#[must_use]
pub fn allow_output(ws: &str, context: Option<&str>) -> String {
    let mut out = Map::new();

    out.insert("hookEventName".into(), "PreToolUse".into());
    out.insert("permissionDecision".into(), "allow".into());
    out.insert(
        "permissionDecisionReason".into(),
        format!("overbridge guard: {ws} is marked ready for cleanup and holds no unsaved work")
            .into(),
    );

    if let Some(ch) = context.filter(|ch| !ch.is_empty()) {
        out.insert("additionalContext".into(), ch.into());
    }

    serde_json::json!({ "hookSpecificOutput": out }).to_string()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    #[rstest]
    #[case("overbridge rm ws1", Some("ws1"))]
    #[case("ws rm a.b-c_d", Some("a.b-c_d"))]
    #[case("overbridge rm ws1 --force", None)]
    #[case("FOO=1 overbridge rm ws1", None)]
    #[case("overbridge rm ws1; ls", None)]
    #[case("overbridge rm -rf", None)]
    #[case("overbridge rm", None)]
    #[case("overbridge rm $(x)", None)]
    #[case("git rm ws1", None)]
    fn the_command_names_one_workspace(#[case] command: &str, #[case] want: Option<&str>) {
        assert_eq!(target_of_command(command).as_deref(), want);
    }

    #[rstest]
    #[case(RM_TOOL, json!({"workspace": "ws1"}), Some("ws1"))]
    #[case(RM_TOOL, json!({"workspace": "ws1", "force": false}), Some("ws1"))]
    #[case(RM_TOOL, json!({"workspace": "ws1", "force": true}), None)]
    #[case(RM_TOOL, json!({"workspace": "ws1", "other": 1}), None)]
    #[case(RM_TOOL, json!({"workspace": "-x"}), None)]
    #[case(RM_TOOL, json!({}), None)]
    #[case("mcp__overbridge__status", json!({"workspace": "ws1"}), None)]
    fn the_tool_names_one_workspace(
        #[case] tool: &str,
        #[case] input: Value,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(target_of_tool(tool, input.as_object()).as_deref(), want);
    }

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();

        assert!(ok, "git {args:?}");
    }

    /// Workspace `ws1` with one pushed clone `app`; the state adds `extra` to a mark at its HEAD.
    fn world(
        extra: &Value,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let meta = root.join(".overbridge");
        let origin = dir.path().join("origin.git");
        let wt = root.join("ws1").join("app");

        std::fs::create_dir_all(&meta).unwrap();
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, &["init", "-q", "--bare"]);
        std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
        let base = dir.path().join("base");

        sh(
            &root,
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                base.to_str().unwrap(),
            ],
        );
        std::fs::write(base.join("f"), "x").unwrap();
        sh(&base, &["add", "f"]);
        sh(&base, &["commit", "-q", "-m", "x"]);
        sh(&base, &["push", "-q", "origin", "HEAD"]);
        sh(
            &base,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );

        let head = Command::new("git")
            .arg("-C")
            .arg(&wt)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        let sha = String::from_utf8(head.stdout).unwrap().trim().to_owned();
        let mut workspace = json!({ "repos": { "app": {} }, "cleanup": { "reason": "done", "at": "t", "heads": { "app": sha } } });

        for (key, value) in extra.as_object().unwrap() {
            workspace[key] = value.clone();
        }

        std::fs::write(
            meta.join("state.json"),
            json!({ "workspaces": { "ws1": workspace } }).to_string(),
        )
        .unwrap();

        (dir, root, meta, wt)
    }

    #[test]
    fn a_marked_clean_workspace_is_allowed() {
        let (_d, root, meta, _wt) = world(&json!({}));

        assert_eq!(verdict(&root, &meta, "ws1"), Ok(()));
    }

    #[rstest]
    #[case(json!({"admin": {}}), "an admin workspace is removed by the user")]
    #[case(json!({"review": {}}), "a review environment is removed by the user")]
    #[case(json!({"removing": {}}), "it is already being removed")]
    #[case(json!({"cleanup": null}), "it is not marked ready for cleanup, or a commit, push or PR since cleared the mark")]
    #[case(json!({"repos": {"app": {"pr": 3}}}), "it is not marked ready for cleanup, or a commit, push or PR since cleared the mark")]
    fn a_kind_or_stale_mark_is_refused(#[case] extra: Value, #[case] reason: &str) {
        let (_d, root, meta, _wt) = world(&extra);

        assert_eq!(
            verdict(&root, &meta, "ws1").map_err(|why| why.to_string()),
            Err(reason.to_owned())
        );
    }

    #[rstest]
    #[case::no_repo(json!({}), Ok(()))]
    #[case::repo_added(json!({"app": {}}), Err(Refusal::NotMarked))]
    fn a_mark_with_no_heads_lasts_while_no_repo_is_held(
        #[case] repos: Value,
        #[case] want: Result<(), Refusal>,
    ) {
        let extra = json!({"repos": repos, "cleanup": {"reason": "filed", "at": "t", "heads": {}}});
        let (_d, root, meta, _wt) = world(&extra);

        assert_eq!(verdict(&root, &meta, "ws1"), want);
    }

    #[test]
    fn unsaved_work_is_refused() {
        let (_d, root, meta, wt) = world(&json!({}));

        std::fs::write(wt.join("g"), "y").unwrap();

        assert_eq!(
            verdict(&root, &meta, "ws1"),
            Err(Refusal::Unsaved("app".to_owned()))
        );
    }

    #[test]
    fn a_status_that_cannot_be_read_is_refused() {
        let (_d, root, meta, wt) = world(&json!({}));

        sh(&wt, &["config", "status.showUntrackedFiles", "bogus"]);

        assert_eq!(
            verdict(&root, &meta, "ws1"),
            Err(Refusal::Unsaved("app".to_owned()))
        );
    }

    #[rstest]
    #[case(1, "1 proposal still wait on the user")]
    #[case(2, "2 proposals still wait on the user")]
    fn open_proposals_are_refused(#[case] count: usize, #[case] reason: &str) {
        let (_d, root, meta, _wt) = world(&json!({}));
        let one = json!({"id": 1, "dir": "d", "file": "f", "kind": "docs", "why": "w", "diff": "x", "status": "pending", "rev": 1});
        let done = json!({"id": 2, "dir": "d", "file": "f", "kind": "docs", "why": "w", "diff": "x", "status": "approved", "rev": 1});
        let mut list = vec![done; 1];

        list.extend(std::iter::repeat_n(one, count));
        std::fs::create_dir_all(meta.join("propose")).unwrap();
        std::fs::write(
            meta.join("propose/ws1.json"),
            json!({"v": 1, "nextId": 9, "proposals": list}).to_string(),
        )
        .unwrap();

        assert_eq!(
            verdict(&root, &meta, "ws1").map_err(|why| why.to_string()),
            Err(reason.to_owned())
        );
    }

    #[test]
    fn an_unknown_workspace_is_refused() {
        let (_d, root, meta, _wt) = world(&json!({}));

        assert_eq!(
            verdict(&root, &meta, "nope"),
            Err(Refusal::Unknown("nope".to_owned()))
        );
    }

    #[test]
    fn a_damaged_state_refuses_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), r#"{"workspaces":[]}"#).unwrap();

        assert_eq!(
            verdict(dir.path(), dir.path(), "ws1"),
            Err(Refusal::State(
                "state.json: workspaces is an array, not a mapping".to_owned()
            ))
        );
    }

    #[test]
    fn the_allow_output_carries_advice_beside_the_decision() {
        assert_eq!(
            allow_output("ws1", Some("tip")),
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","permissionDecisionReason":"overbridge guard: ws1 is marked ready for cleanup and holds no unsaved work","additionalContext":"tip"}}"#
        );
    }
}
