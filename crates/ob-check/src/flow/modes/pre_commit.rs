//! `check --pre-commit`: the repo's pre-commit tools over what the branch changed, as one plain check (`checkPreCommitCmd`).

use std::path::Path;

use ob_cli::Env;
use ob_shellview::split_command;
use ob_ws::{pre_commit_replacement, with_base};
use serde_json::{Map, Value};

use super::{BaseError, default_branch};
use crate::args::{self, ModeRun, Parsed};
use crate::flow::{Exit, HOLD_ENV, refused, run_plain, stopped};
use crate::flow_git::{git_in, run_bounded};

/// How long one `git` call of this mode may run.
const GIT_TIMEOUT_MS: u64 = 30_000;
/// The largest `git` output read.
const GIT_MAX_BYTES: usize = 16 * 1024 * 1024;
/// The file of the last passes, in the workspace's scratch folder.
const PASS_FILE: &str = "pre-commit-pass.json";

fn git_text(dir: &Path, words: &[&str]) -> Option<String> {
    let mut cmd = git_in(dir);
    cmd.args(words);

    run_bounded(cmd, GIT_TIMEOUT_MS, GIT_MAX_BYTES)
        .map(|text| text.trim_end_matches('\n').to_owned())
}

/// What `check --pre-commit` passed on: the tree HEAD commits, the base it was diffed against, and the command.
fn stamp_of(tree: &str, base: &str, command: &str) -> String {
    format!("{tree}:{base}:{command}")
}

/// Whether the run may be skipped: this exact stamp passed before and the worktree is clean.
fn passed(passes: &Map<String, Value>, repo: &str, stamp: Option<&str>, clean: bool) -> bool {
    clean && stamp.is_some() && passes.get(repo).and_then(Value::as_str) == stamp
}

/// The passes after a run: recorded only for a pass that left the worktree clean; anything else drops the repo's entry.
fn passes_after(
    mut passes: Map<String, Value>,
    repo: &str,
    stamp: Option<&str>,
    code: i32,
    clean: bool,
) -> Map<String, Value> {
    passes.shift_remove(repo);

    if let (0, true, Some(stamp)) = (code, clean, stamp) {
        passes.insert(repo.to_owned(), Value::String(stamp.to_owned()));
    }

    passes
}

fn read_passes(file: &Path) -> Map<String, Value> {
    let parsed: Option<Value> = std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());

    match parsed {
        Some(Value::Object(found)) => found
            .into_iter()
            .filter(|(_, stamp)| stamp.is_string())
            .collect(),
        _ => Map::new(),
    }
}

/// `branchBase`: the layer below the branch in its gh stack, else `origin/<default>`.
fn branch_base(env: &Env, dir: &Path, repo: &str) -> Result<String, BaseError> {
    let branch = git_text(dir, &["branch", "--show-current"]).unwrap_or_default();
    let layers = ob_stacks::stack_branches(&env.root, repo, &branch);
    let below = layers
        .iter()
        .position(|layer| *layer == branch)
        .and_then(|at| at.checked_sub(1))
        .and_then(|at| layers.get(at));

    below.map_or_else(
        || default_branch(env, repo).map(|name| format!("origin/{name}")),
        |layer| Ok(layer.clone()),
    )
}

pub(super) fn run(
    env: &Env,
    args: &ModeRun,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    // the agent hold and wake path is TypeScript's until it is ported
    if ["CLAUDECODE", HOLD_ENV]
        .iter()
        .any(|key| vars(key).is_some_and(|value| !value.is_empty()))
    {
        return Exit::Fallback;
    }
    let target = args::locate(env, &args.at).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(stop) => return stopped(log, stop),
    };
    let pre = target.config.pointer("/preCommit");
    let skip = pre
        .and_then(|section| section.get("skip"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let configured = pre
        .and_then(|section| section.get("run"))
        .and_then(Value::as_str);
    let Some(replacement) = pre_commit_replacement(&target.dir, skip, configured, &git_text) else {
        log(&format!(
            "overbridge check --pre-commit: commits in {} run its pre-commit hook as usual (there is none, `pre-commit.skip` is false, or nothing replaces it), so there is nothing to run",
            target.repo
        ));

        return Exit::Code(0);
    };
    let base = match &args.base {
        Some(base) => base.clone(),
        None => match branch_base(env, &target.dir, &target.repo) {
            Ok(base) => base,
            Err(fault) => return refused(log, &fault.to_string()),
        },
    };
    let command = with_base(&replacement, &base);
    let words = match split_command(&command).as_deref() {
        Ok([only]) => only.clone(),
        _ => {
            return refused(
                log,
                &format!(
                    "overbridge check --pre-commit: '{command}' is not one simple command, so overbridge check cannot run it; set `pre-commit.run` in overbridge.yml to one command, such as a package script"
                ),
            );
        }
    };
    let stamp = git_text(&target.dir, &["rev-parse", "HEAD^{tree}", &base]).and_then(|text| {
        let mut revs = text.split('\n');

        match (revs.next(), revs.next(), revs.next()) {
            (Some(tree), Some(base_rev), None) if !tree.is_empty() && !base_rev.is_empty() => {
                Some(stamp_of(tree, base_rev, &command))
            }
            _ => None,
        }
    });
    let clean =
        || git_text(&target.dir, &["status", "--porcelain"]).is_some_and(|text| text.is_empty());
    let dir = env.root.join(".overbridge").join("tmp").join(&target.ws);

    if std::fs::create_dir_all(&dir).is_err() {
        return Exit::Fallback;
    }
    let file = dir.join(PASS_FILE);

    if !args.at.force && passed(&read_passes(&file), &target.repo, stamp.as_deref(), clean()) {
        log(&format!(
            "overbridge check --pre-commit: already passed on this tree and base, not running it again (--force runs it anyway): {command}"
        ));

        return Exit::Code(0);
    }
    let parsed = Parsed {
        repo: Some(target.repo.clone()),
        dir: None,
        fresh: false,
        quiet: false,
        tail: None,
        grep: None,
        command: words,
        ..args.at.clone()
    };
    let code = match run_plain(env, &parsed, None, vars, log) {
        Exit::Code(code) => code,
        Exit::Fallback => return Exit::Fallback,
    };
    let settled = clean();

    if code == 0 && !settled {
        log(
            "overbridge check --pre-commit: the tools changed files; commit them, and the next run checks the new commit",
        );
    }
    let next = passes_after(
        read_passes(&file),
        &target.repo,
        stamp.as_deref(),
        code,
        settled,
    );

    if let Ok(text) = serde_json::to_string(&Value::Object(next)) {
        drop(std::fs::write(&file, text));
    }

    Exit::Code(code)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn passes(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn a_pass_skips_only_on_the_same_stamp_and_a_clean_tree() {
        let known = passes(&json!({"web": "t:b:c"}));

        assert!(passed(&known, "web", Some("t:b:c"), true));
        assert!(!passed(&known, "web", Some("t:b:c"), false));
        assert!(!passed(&known, "web", Some("t2:b:c"), true));
        assert!(!passed(&known, "api", Some("t:b:c"), true));
        assert!(!passed(&known, "web", None, true));
    }

    #[test]
    fn a_clean_pass_is_recorded_last_and_anything_else_drops_the_repo() {
        let before = passes(&json!({"web": "old", "api": "kept"}));

        assert_eq!(
            serde_json::to_string(&passes_after(before.clone(), "web", Some("new"), 0, true)).ok(),
            Some(r#"{"api":"kept","web":"new"}"#.to_owned())
        );
        for (code, clean) in [(1, true), (0, false)] {
            assert_eq!(
                serde_json::to_string(&passes_after(
                    before.clone(),
                    "web",
                    Some("new"),
                    code,
                    clean
                ))
                .ok(),
                Some(r#"{"api":"kept"}"#.to_owned())
            );
        }
    }
}
