//! Appends a `stage` history record when a workspace's progress bar moves stage, once per move.
//!
//! `<meta>/progress/<ws>.stage.json` holds the last recorded stage. The first writer to see a
//! change and take `<file>.lock` (a `mkdir` folder, tried once, never waited on) appends the record.
//!
//! A view without the workspace's `top` data (obd just after a restart, `obd sidebar-duties` beside
//! a running obd) does not see its PRs, so it never moves a mark that a view with that data has
//! judged. With no daemon alive no view holds that data, and `obd sidebar-duties` judges every mark.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ob_fs::write_atomic_mode;
use ob_history::store::{append_record, file_for};
use ob_view::cards::{Progress, cell_of};
use serde::Serialize;
use serde_json::Value;

/// An older lock belongs to a writer that died holding it.
const LOCK_STALE_MS: u64 = 60_000;

/// The history's `stage` record; keep the key order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageRecord {
    pub kind: &'static str,
    pub at: u64,
    pub stage: String,
    /// The stage's cell state on entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Mergeable once every cell up to it is settled, else the current stage.
#[must_use]
pub fn tracked_stage(progress: &Progress) -> &str {
    if progress.mergeable {
        "mergeable"
    } else {
        &progress.current
    }
}

/// None when `stage` equals `recorded`; `cell` is its cell's state.
#[must_use]
pub fn stage_record(
    stage: &str,
    cell: Option<&str>,
    recorded: Option<&str>,
    at: u64,
) -> Option<StageRecord> {
    (recorded != Some(stage)).then(|| StageRecord {
        kind: "stage",
        at,
        stage: stage.to_owned(),
        cell: cell.map(str::to_owned),
        from: recorded.map(str::to_owned),
    })
}

/// `<meta>/progress/<ws>.stage.json`.
#[must_use]
pub fn stage_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("progress").join(format!("{ws}.stage.json"))
}

/// The last recorded stage.
struct Mark {
    stage: String,
    /// When it was entered, in epoch ms.
    at: Value,
    /// Whether a view holding the workspace's `top` data judged it.
    held: bool,
}

/// A workspace's last noted stage and mark file time.
struct Seen {
    stage: String,
    held: bool,
    mark_at: Option<u64>,
}

/// Never fails: the next tick retries.
pub struct StageNotes {
    meta: PathBuf,
    now_ms: Box<dyn Fn() -> u64 + Send>,
    seen: HashMap<String, Seen>,
}

impl fmt::Debug for StageNotes {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("StageNotes")
            .field("meta", &self.meta)
            .field("seen", &self.seen.len())
            .finish_non_exhaustive()
    }
}

impl StageNotes {
    #[must_use]
    pub fn new(meta: PathBuf, now_ms: Box<dyn Fn() -> u64 + Send>) -> Self {
        Self {
            meta,
            now_ms,
            seen: HashMap::new(),
        }
    }

    /// Records the stage of `ws` if it changed; an unchanged bar costs one stat.
    /// `held` says the view of `progress` had the workspace's `top` data.
    pub fn note(&mut self, ws: &str, progress: &Progress, held: bool) {
        let stage = tracked_stage(progress);
        let file = stage_file(&self.meta, ws);

        if self.seen.get(ws).is_some_and(|last| {
            last.stage == stage && last.held == held && last.mark_at == modified_ms(&file)
        }) {
            return;
        }
        let now = (self.now_ms)();
        let lock = lock_of(&file);
        let mut done = false;

        if with_lock(&lock, now, || {
            done = self.record(ws, &file, (progress, held), now);
        }) && done
        {
            self.seen.insert(
                ws.to_owned(),
                Seen {
                    stage: stage.to_owned(),
                    held,
                    mark_at: modified_ms(&file),
                },
            );
        }
    }

    /// Appends then moves the mark; false when a write failed.
    fn record(&self, ws: &str, file: &Path, view: (&Progress, bool), now: u64) -> bool {
        let (progress, held) = view;
        let stage = tracked_stage(progress);
        let mark = read_mark(file);

        if !held && mark.as_ref().is_some_and(|mark| mark.held) {
            return true;
        }
        let from = mark.as_ref().map(|mark| mark.stage.as_str());
        let Some(record) = stage_record(stage, cell_of(progress, stage), from, now) else {
            return mark
                .filter(|mark| held && !mark.held)
                .is_none_or(|mark| write_mark(file, &Mark { held, ..mark }));
        };
        let history = file_for(&self.meta.join("history"), ws);
        let next = Mark {
            stage: stage.to_owned(),
            at: now.into(),
            held,
        };

        append_record(&history, &record).is_ok() && write_mark(file, &next)
    }
}

/// False when the write failed.
fn write_mark(file: &Path, mark: &Mark) -> bool {
    let json = serde_json::json!({ "stage": mark.stage, "at": mark.at, "held": mark.held });

    write_atomic_mode(file, format!("{json}\n").as_bytes(), 0o600).is_ok()
}

fn lock_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();

    name.push(".lock");

    PathBuf::from(name)
}

/// In epoch ms.
fn modified_ms(path: &Path) -> Option<u64> {
    let elapsed = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;

    u64::try_from(elapsed.as_millis()).ok()
}

/// None when the mark is missing, torn or has no numeric `at`.
fn read_mark(file: &Path) -> Option<Mark> {
    let raw: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    let at = raw.get("at").filter(|at| at.is_number())?.clone();

    Some(Mark {
        stage: raw.get("stage")?.as_str()?.to_owned(),
        at,
        held: raw.get("held").and_then(Value::as_bool) == Some(true),
    })
}

/// Tries once; removes a stale lock so the next try can take it.
fn try_lock(lock: &Path, now: u64) -> bool {
    if let Some(parent) = lock.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    match fs::DirBuilder::new().create(lock) {
        Ok(()) => true,
        Err(err) => {
            if err.kind() == ErrorKind::AlreadyExists
                && let Ok(Some(aside)) = ob_fs::set_stale_aside(lock, |held| {
                    modified_ms(held).is_some_and(|at| now.saturating_sub(at) > LOCK_STALE_MS)
                })
            {
                drop(fs::remove_dir(aside));
            }

            false
        }
    }
}

/// False, without running `work`, when the lock is held.
fn with_lock(lock: &Path, now: u64, work: impl FnOnce()) -> bool {
    if !try_lock(lock, now) {
        return false;
    }
    work();
    drop(fs::remove_dir(lock));

    true
}
