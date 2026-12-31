//! Shared by the audited commands (`repo unlock`, `scratch-tree`): the history audit record, the shell-bound
//! workspace check, and path resolution that never trusts a symlink.

use std::path::{Component, Path, PathBuf};

use ob_cli::Env;
use ob_config::CommentMode;
use ob_proc::ProcFs;
use ob_proc::tree::{ancestry, by_pid_of};
use serde_json::json;

use crate::registry::Failed;
use crate::{Exit, Io};

/// A history file is cut to its newest half once it passes this size.
const MAX_HISTORY_BYTES: u64 = 4 * 1024 * 1024;

/// `path.resolve`: `part` against `base`, normalised without touching the disk.
pub(crate) fn resolve(base: &Path, part: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for component in base.join(part).components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// The longest existing prefix resolved, the rest appended; None for a dangling symlink.
pub(crate) fn real_path(path: &Path) -> Option<PathBuf> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path.to_path_buf();

    loop {
        if let Ok(real) = std::fs::canonicalize(&current) {
            return Some(tail.iter().rev().fold(real, |acc, part| acc.join(part)));
        }
        if std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.is_symlink()) {
            return None;
        }
        tail.push(current.file_name()?.to_owned());
        current = current.parent()?.to_path_buf();
    }
}

/// What an audited command writes to the workspace's history. Never fails the command: a record that could not be written is said on stderr.
pub(crate) struct Audit<'audit> {
    pub(crate) history: PathBuf,
    pub(crate) ws: &'audit str,
    pub(crate) now_ms: u64,
    /// The `AuditAction` this run is recorded as.
    pub(crate) action: &'static str,
}

impl Audit<'_> {
    pub(crate) fn record(
        &self,
        target: &str,
        ok: bool,
        detail: Option<&str>,
        err: &mut dyn std::io::Write,
    ) {
        let mut line = json!({"kind": "audit", "at": self.now_ms, "action": self.action, "target": target, "ok": ok});

        if let (Some(text), Some(map)) = (detail, line.as_object_mut()) {
            map.insert("detail".to_owned(), json!(text));
        }
        let file = self.history.join(format!("{}.jsonl", safe_name(self.ws)));
        let written = std::fs::DirBuilder::new()
            .recursive(true)
            .mode_700()
            .create(&self.history)
            .map_err(|source| source.to_string())
            .and_then(|()| ob_fs::append(&file, &[line]).map_err(|source| source.to_string()))
            .and_then(|()| cut_to_newest_half(&file).map_err(|source| source.to_string()));

        if let Err(why) = written {
            drop(writeln!(err, "warning: audit record not written: {why}"));
        }
    }
}

pub(crate) trait Mode700 {
    fn mode_700(&mut self) -> &mut Self;
}

impl Mode700 for std::fs::DirBuilder {
    fn mode_700(&mut self) -> &mut Self {
        std::os::unix::fs::DirBuilderExt::mode(self, 0o700)
    }
}

pub(crate) fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

pub(crate) fn cut_to_newest_half(file: &Path) -> std::io::Result<()> {
    if std::fs::metadata(file)?.len() <= MAX_HISTORY_BYTES {
        return Ok(());
    }
    let text = std::fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default();

    ob_fs::write_atomic_mode(file, format!("{}\n", kept.join("\n")).as_bytes(), 0o600)
        .map_err(Into::into)
}

pub(crate) fn fail(io: &mut Io<'_>, why: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {why}"));
    Exit::Code(1)
}

/// Whether this process runs under an agent: `CLAUDECODE` is set or an ancestor is `claude`.
pub(crate) fn is_agent() -> bool {
    if std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty()) {
        return true;
    }
    let Some(procs) = ProcFs::system().and_then(|fs| fs.list_proc_info(&[], false)) else {
        return false;
    };
    let by_pid = by_pid_of(&procs);

    ancestry(&by_pid, std::process::id())
        .iter()
        .any(|proc| proc.comm == "claude")
}

/// The workspace under `root` that `dir` is in, unless hidden.
pub(crate) fn workspace_in(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// The repos `ws` claims, in state order, or the reason there is no such workspace.
pub(crate) fn repos_of(env: &Env, ws: &str) -> Result<Vec<String>, Failed> {
    let text = std::fs::read_to_string(env.meta().join("state.json")).unwrap_or_default();
    let state: serde_json::Value = if text.is_empty() {
        json!({"version": 1, "workspaces": {}})
    } else {
        serde_json::from_str(&text).map_err(|source| Failed(source.to_string()))?
    };
    let record = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .ok_or_else(|| Failed(format!("no workspace '{ws}'")))?;

    Ok(record
        .get("repos")
        .and_then(serde_json::Value::as_object)
        .map_or_default(|repos| repos.keys().cloned().collect()))
}

/// What an agent of this workspace may do with a comment (`comments.mode`); a person may always post.
pub(crate) fn comment_mode(env: &Env, under_agent: bool) -> CommentMode {
    if !under_agent {
        return CommentMode::All;
    }
    let text = std::fs::read_to_string(env.meta().join("state.json")).unwrap_or_default();
    let Ok(state) =
        serde_json::from_str::<serde_json::Value>(if text.is_empty() { "{}" } else { &text })
    else {
        return CommentMode::None;
    };
    let repos = env
        .name
        .as_deref()
        .and_then(|ws| state.get("workspaces")?.get(ws)?.get("repos")?.as_object())
        .map_or_default(|repos| repos.keys().cloned().collect::<Vec<_>>());

    ob_config::comment_mode(&env.root, &repos)
}

/// Why an agent may post no comment from this workspace, if it may not.
pub(crate) fn comment_refusal(env: &Env, under_agent: bool) -> Option<&'static str> {
    comment_mode(env, under_agent).refusal()
}

/// The workspace this process is bound to. A shell in another workspace's folder is refused; an agent outside every
/// workspace may run only from its own workspace's scratch folder.
pub(crate) fn bound_workspace(env: &Env) -> Result<&str, Failed> {
    let Some(ws) = env.name.as_deref() else {
        return Err(Failed(
            "not inside a workspace. Either cd into one or pass --ws <name>".to_owned(),
        ));
    };
    let here = workspace_in(&env.root, &env.cwd);

    if let Some(other) = here.as_deref().filter(|here| *here != ws) {
        return Err(Failed(format!(
            "this shell is in workspace {other} but is bound to {ws}. Run it from {ws}"
        )));
    }
    if here.is_none() && is_agent() && !env.cwd.starts_with(env.meta().join("tmp").join(ws)) {
        return Err(Failed(format!(
            "this shell is outside every workspace. Run this from {ws}'s own folder"
        )));
    }

    Ok(ws)
}

/// The positional words of an audited command, or the option error. After `--` every word is positional.
pub(crate) fn words_of<'a>(args: &[&'a str]) -> Result<Vec<&'a str>, Failed> {
    let mut words = Vec::new();
    let mut literal = false;

    for arg in args {
        if literal || !arg.starts_with('-') || *arg == "-" {
            words.push(*arg);
        } else if *arg == "--" {
            literal = true;
        } else {
            return Err(Failed(format!(
                "Unknown option '{arg}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{arg}\""
            )));
        }
    }

    Ok(words)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::off("none", true, Some(ob_config::COMMENT_REFUSAL))]
    #[case::on("all", true, None)]
    #[case::a_person("none", false, None)]
    fn comments_mode_refuses_an_agent(
        #[case] mode: &str,
        #[case] under_agent: bool,
        #[case] refusal: Option<&str>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            cwd: dir.path().to_path_buf(),
            root: dir.path().to_path_buf(),
            name: Some("ws1".to_owned()),
        };
        std::fs::create_dir_all(env.meta()).unwrap();
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"workspaces":{"ws1":{"repos":{"app":{}}}}}"#,
        )
        .unwrap();
        std::fs::write(
            env.root.join("config.yml"),
            format!("version: 1\nrepos:\n  app:\n    comments: {{ mode: {mode} }}\n"),
        )
        .unwrap();

        assert_eq!(comment_refusal(&env, under_agent), refusal);
    }
}
