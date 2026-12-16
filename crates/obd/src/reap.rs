//! The reap pass: kill the processes of workspaces that are gone and move aside the folders only they kept alive.
//! Ports `reap` and `deadTmpFiles` of `src/reap.ts`; the real effects are in `reap_run`.

use crate::pass::PassError;
use std::collections::HashSet;

use ob_proc::model::ProcInfo;
use ob_proc::tree::{OrphanInput, Orphans, ancestry, by_pid_of, orphan_procs};
use serde::Serialize;

/// How long a folder reap moved aside stays in `<meta>/reaped` before a pass deletes it.
pub const REAPED_KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// How long a process gets to exit on SIGTERM before SIGKILL.
pub const TERM_GRACE_MS: u64 = 3_000;

/// A hook killed at its timeout leaves its temp file behind; one this old whose pid is gone is swept.
pub const TMP_GRACE_MS: u64 = 60_000;

/// A husk that could not be moved, with why; the next pass tries again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failed {
    pub ws: String,
    pub error: String,
}

/// What one pass found and stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReapReport {
    pub orphans: Vec<Orphans>,
    /// Folders of gone workspaces that only those processes kept re-creating, moved aside once they stopped.
    pub husks: Vec<String>,
    pub failed: Vec<Failed>,
}

/// What a pass reads.
pub trait ReapRead {
    /// Every workspace state lists; `None` when state cannot be read, which leaves orphans alone.
    fn known(&self) -> Option<HashSet<String>>;
    /// Whether the folder still holds a workspace: a worktree, or overbridge's generated `.claude` or `.agents`.
    fn holds_workspace(&self, ws: &str) -> bool;
    fn folder_exists(&self, ws: &str) -> bool;
    /// Folders an earlier pass could not move; their processes are gone, so only this list brings them back.
    fn pending(&self) -> Vec<String>;
}

/// What a pass changes.
pub trait ReapEffects {
    /// Move the folder of `ws` aside, where `prune` deletes it later.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the folder cannot be moved aside.
    fn remove_folder(&mut self, ws: &str) -> Result<(), PassError>;
    /// Delete folders moved aside more than `REAPED_KEEP_MS` ago.
    fn prune(&mut self);
    fn set_pending(&mut self, ws: &[String]);
    fn kill(&mut self, pids: &[u32]);
}

/// The effects a pass needs, so a test can fake them: anything that has both parts.
pub trait ReapDeps: ReapRead + ReapEffects {}

impl<Item: ReapRead + ReapEffects> ReapDeps for Item {}

/// What a pass reads besides its effects.
#[derive(Debug, Clone, Copy)]
pub struct ReapInput<'a> {
    pub procs: &'a [ProcInfo],
    pub root: &'a str,
    /// The caller; it and its ancestors are never killed.
    pub self_pid: u32,
    pub dry_run: bool,
}

/// `NAME_RE`: a workspace name is what may reach a path.
#[must_use]
pub fn is_workspace_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|item| item.is_ascii_alphanumeric())
        && chars.all(|item| item.is_ascii_alphanumeric() || matches!(item, '.' | '_' | '-'))
}

/// One pass: kill processes left by gone workspaces.
pub fn reap(input: &ReapInput<'_>, deps: &mut dyn ReapDeps) -> ReapReport {
    let by_pid = by_pid_of(input.procs);
    let keep: HashSet<u32> = ancestry(&by_pid, input.self_pid)
        .iter()
        .map(|item| item.pid)
        .collect();
    let known = deps.known();
    let orphans = known.as_ref().map_or_else(Vec::new, |known| {
        orphan_procs(&OrphanInput {
            procs: input.procs,
            root: input.root,
            known,
            holds_workspace: &|ws| deps.holds_workspace(ws),
            keep: &keep,
        })
    });

    if !input.dry_run {
        let pids: Vec<u32> = orphans
            .iter()
            .flat_map(|entry| entry.pids.iter().copied())
            .collect();
        deps.kill(&pids);
    }

    let retries: Vec<String> = known.as_ref().map_or_else(Vec::new, |known| {
        deps.pending()
            .into_iter()
            .filter(|ws| !known.contains(ws))
            .collect()
    });

    // OVERBRIDGE_NAME comes from a process's environment, so a name that is not a workspace name never reaches a path
    let mut seen = HashSet::new();
    let candidates: Vec<String> = orphans
        .iter()
        .map(|entry| entry.ws.clone())
        .chain(retries)
        .filter(|ws| seen.insert(ws.clone()))
        .filter(|ws| is_workspace_name(ws) && deps.folder_exists(ws) && !deps.holds_workspace(ws))
        .collect();

    if input.dry_run {
        return ReapReport {
            orphans,
            husks: candidates,
            failed: Vec::new(),
        };
    }

    let mut husks = Vec::new();
    let mut failed = Vec::new();
    for ws in candidates {
        match deps.remove_folder(&ws) {
            Ok(()) => husks.push(ws),
            Err(error) => failed.push(Failed {
                ws,
                error: error.to_string(),
            }),
        }
    }
    deps.prune();
    let pending: Vec<String> = failed.iter().map(|file| file.ws.clone()).collect();
    deps.set_pending(&pending);

    ReapReport {
        orphans,
        husks,
        failed,
    }
}

/// The `reap.log` lines for a report, without their time stamps.
#[must_use]
pub fn log_lines(report: &ReapReport, reaped_dir: &str) -> Vec<String> {
    let join = |pids: &[u32]| {
        pids.iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    report
        .orphans
        .iter()
        .map(|item| format!("gone workspace {} pids={}", item.ws, join(&item.pids)))
        .chain(
            report
                .husks
                .iter()
                .map(|ws| format!("moved the folder of gone workspace {ws} to {reaped_dir}")),
        )
        .chain(report.failed.iter().map(|file| {
            format!(
                "could not move the folder of gone workspace {}: {}",
                file.ws, file.error
            )
        }))
        .collect()
}

/// A temp file name `<anything>.<pid>.tmp` and when it was last written.
#[derive(Debug, Clone, PartialEq)]
pub struct TmpFile {
    pub name: String,
    pub mtime_ms: f64,
}

/// The pid in a `.<pid>.tmp` name.
#[must_use]
pub fn tmp_pid(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".tmp")?;
    let (_, digits) = stem.rsplit_once('.')?;
    if digits.is_empty() || !digits.bytes().all(|right| right.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The temp files whose writer is gone and that are at least `TMP_GRACE_MS` old.
#[must_use]
pub fn dead_tmp_files(files: &[TmpFile], alive: &dyn Fn(u32) -> bool, now_ms: f64) -> Vec<String> {
    #[expect(clippy::cast_precision_loss, reason = "a minute fits an f64 exactly")]
    let grace = TMP_GRACE_MS as f64;
    files
        .iter()
        .filter(|file| {
            now_ms - file.mtime_ms >= grace && tmp_pid(&file.name).is_some_and(|item| !alive(item))
        })
        .map(|file| file.name.clone())
        .collect()
}
