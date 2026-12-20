//! The proposal batch of one workspace, `<meta>/propose/<ws>.json` (`src/change-proposal-store.ts`). The agent and the review pane both
//! write it, so every change is a read-modify-write under an mkdir lock, written by atomic rename.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_fs::{Pace as _, SystemPace};

use serde_json::Value;
use thiserror::Error;

use crate::classify::Kind;
use crate::model::{Batch, ChangeProposal, Status};

const LOCK_WAIT: Duration = Duration::from_millis(2_000);
const LOCK_STALE: Duration = Duration::from_millis(5_000);
const LOCK_RETRY: Duration = Duration::from_millis(10);

fn batch_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("propose").join(format!("{ws}.json"))
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn whole(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

/// One stored proposal, or none when a field is missing or of the wrong kind.
fn proposal_of(value: &Value) -> Option<ChangeProposal> {
    value.as_object()?;

    Some(ChangeProposal {
        id: whole(value, "id")?,
        dir: text(value, "dir")?,
        file: text(value, "file")?,
        kind: Kind::parse_word(&text(value, "kind")?)?,
        why: text(value, "why")?,
        diff: text(value, "diff")?,
        applied: value.get("applied").and_then(Value::as_bool) == Some(true),
        status: Status::parse_word(&text(value, "status")?)?,
        rev: whole(value, "rev")?,
        note: text(value, "note"),
        reported: value.get("reported").and_then(Value::as_bool),
        error: text(value, "error"),
    })
}

fn pid_of(value: &Value, key: &str) -> Option<u32> {
    whole(value, key).and_then(|number| u32::try_from(number).ok())
}

/// The batch in `raw`; an empty one when it is not a batch.
fn parse_batch(raw: &str) -> Batch {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return Batch::empty();
    };
    let Some(list) = value.get("proposals").and_then(Value::as_array) else {
        return Batch::empty();
    };

    if value.get("v").and_then(Value::as_u64) != Some(1) {
        return Batch::empty();
    }

    Batch {
        version: 1,
        next_id: whole(&value, "nextId").unwrap_or(1),
        proposals: list.iter().filter_map(proposal_of).collect(),
        waiter: pid_of(&value, "waiter"),
        ui: pid_of(&value, "ui"),
    }
}

/// The stored batch; an empty one when there is none or it does not read.
#[must_use]
pub fn read_batch(meta: &Path, ws: &str) -> Batch {
    fs::read_to_string(batch_path(meta, ws))
        .map_or_else(|_| Batch::empty(), |raw| parse_batch(&raw))
}

#[derive(Debug, Error)]
pub enum UpdateError<E> {
    #[error("propose: {0} is held; try again")]
    Held(String),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Refused(E),
}

fn lock(dir: &Path) -> Result<(), ()> {
    let mut waited = Duration::ZERO;

    while fs::DirBuilder::new().create(dir).is_err() {
        break_stale(dir);

        if waited > LOCK_WAIT {
            return Err(());
        }

        SystemPace.pause(LOCK_RETRY);
        waited = waited.saturating_add(LOCK_RETRY);
    }

    Ok(())
}

fn age_of(path: &Path) -> Option<Duration> {
    fs::metadata(path)
        .and_then(|meta_data| meta_data.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
}

/// Remove a lock a dead process left. It is renamed away first, so of two waiters only one gets it, and put back when the one
/// that was renamed turns out to be a fresh lock another waiter just took.
fn break_stale(dir: &Path) {
    let aside = dir.with_extension(format!(
        "stale.{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis())
    ));

    if age_of(dir).is_none_or(|held| held <= LOCK_STALE) || fs::rename(dir, &aside).is_err() {
        return;
    }

    if age_of(&aside).is_none_or(|held| held <= LOCK_STALE) {
        drop(fs::rename(&aside, dir));

        return;
    }

    drop(fs::remove_dir_all(&aside));
}

fn write_atomic(file: &Path, batch: &Batch) -> io::Result<()> {
    let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
    let body = serde_json::to_string(batch).map_err(io::Error::other)?;
    let result = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut handle| handle.write_all(body.as_bytes()))
        .and_then(|()| fs::rename(&tmp, file));

    if result.is_err() {
        drop(fs::remove_file(&tmp));
    }

    result
}

/// Applies `change` to the stored batch and writes what it returns; hands back that batch. A refusal writes nothing.
///
/// # Errors
///
/// The lock stays held past its wait, a file does not write, or `change` refuses.
pub fn update_batch<E>(
    meta: &Path,
    ws: &str,
    change: impl FnOnce(Batch) -> Result<Batch, E>,
) -> Result<Batch, UpdateError<E>> {
    let file = batch_path(meta, ws);

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(meta.join("propose"))?;

    let lock_dir = PathBuf::from(format!("{}.lock", file.display()));

    lock(&lock_dir).map_err(|()| UpdateError::Held(lock_dir.display().to_string()))?;

    let outcome = change(read_batch(meta, ws))
        .map_err(UpdateError::Refused)
        .and_then(|next| {
            write_atomic(&file, &next)
                .map(|()| next)
                .map_err(UpdateError::Io)
        });

    drop(fs::remove_dir_all(&lock_dir));

    outcome
}
