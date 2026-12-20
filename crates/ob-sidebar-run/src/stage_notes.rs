//! The stage-track writer: each move of a workspace's progress bar to another stage is appended to its
//! history as a `stage` record, once however many sidebars see the move.
//!
//! `<meta>/progress/<ws>.stage.json` holds the stage last recorded. The first sidebar to see a change,
//! holding `<file>.lock` (a folder made by `mkdir`, tried once and never waited on), appends the record.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ob_fs::write_atomic_mode;
use ob_history::store::{append_record, file_for};
use ob_sidebar::{Progress, cell_of};
use serde::Serialize;
use serde_json::Value;

/// A lock folder older than this is a writer that died holding it.
const LOCK_STALE_MS: u64 = 60_000;

/// The stage record the history takes: the keys in the order the TypeScript writer wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageRecord {
    pub kind: &'static str,
    pub at: u64,
    pub stage: String,
    /// The stage's cell state when it was entered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// The stage a bar counts as: mergeable once every cell up to it is settled, else its current stage.
#[must_use]
pub fn tracked_stage(progress: &Progress) -> &str {
    if progress.mergeable {
        "mergeable"
    } else {
        &progress.current
    }
}

/// The record to append when `stage` differs from the one last `recorded`; `cell` is the state of its cell.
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

/// What this tracker last saw of one workspace: its stage and when the mark file last changed.
struct Seen {
    stage: String,
    mark_at: Option<u64>,
}

/// Records the stage moves of the bars it is told about. Never fails: the next poll tries again.
pub struct StageNotes {
    meta: PathBuf,
    now_ms: Box<dyn Fn() -> u64>,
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
    pub fn new(meta: PathBuf, now_ms: Box<dyn Fn() -> u64>) -> Self {
        Self {
            meta,
            now_ms,
            seen: HashMap::new(),
        }
    }

    /// Record `progress`'s stage for `ws` when it differs from the last one recorded. An unchanged
    /// bar costs one stat.
    pub fn note(&mut self, ws: &str, progress: &Progress) {
        let stage = tracked_stage(progress);
        let file = stage_file(&self.meta, ws);

        if self
            .seen
            .get(ws)
            .is_some_and(|last| last.stage == stage && last.mark_at == modified_ms(&file))
        {
            return;
        }
        let now = (self.now_ms)();
        let lock = lock_of(&file);
        let mut done = false;

        if with_lock(&lock, now, || {
            done = self.record(ws, &file, progress, now);
        }) && done
        {
            self.seen.insert(
                ws.to_owned(),
                Seen {
                    stage: stage.to_owned(),
                    mark_at: modified_ms(&file),
                },
            );
        }
    }

    /// Append the record when the mark differs, then move the mark. False when a write failed.
    fn record(&self, ws: &str, file: &Path, progress: &Progress, now: u64) -> bool {
        let stage = tracked_stage(progress);
        let from = read_recorded(file);
        let Some(record) = stage_record(stage, cell_of(progress, stage), from.as_deref(), now)
        else {
            return true;
        };
        let history = file_for(&self.meta.join("history"), ws);
        let mark = serde_json::json!({ "stage": stage, "at": now });

        append_record(&history, &record).is_ok()
            && write_atomic_mode(file, format!("{mark}\n").as_bytes(), 0o600).is_ok()
    }
}

fn lock_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();

    name.push(".lock");

    PathBuf::from(name)
}

/// When `path` last changed, in epoch milliseconds.
fn modified_ms(path: &Path) -> Option<u64> {
    let elapsed = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;

    u64::try_from(elapsed.as_millis()).ok()
}

/// The stage the mark file holds; none when it is missing, torn or has no numeric `at`.
fn read_recorded(file: &Path) -> Option<String> {
    let raw: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;

    raw.get("at")?.as_f64()?;

    raw.get("stage")?.as_str().map(str::to_owned)
}

/// One try at the lock folder; a lock older than the stale time is removed so the next try can take it.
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
                && modified_ms(lock).is_some_and(|at| now.saturating_sub(at) > LOCK_STALE_MS)
            {
                drop(fs::remove_dir(lock));
            }

            false
        }
    }
}

/// Run `work` holding the lock folder; false, without running it, when the lock is held.
fn with_lock(lock: &Path, now: u64, work: impl FnOnce()) -> bool {
    if !try_lock(lock, now) {
        return false;
    }
    work();
    drop(fs::remove_dir(lock));

    true
}
