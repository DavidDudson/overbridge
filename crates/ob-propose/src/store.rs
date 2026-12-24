//! The proposal batch of one workspace, `<meta>/propose/<ws>.json` (`src/change-proposal-store.ts`). The agent and the review pane both
//! write it, so every change is a read-modify-write under the shared state lock (`ob_fs::StateLock`), written by atomic rename.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, StateLock, SystemPace, write_atomic_mode};

use serde_json::Value;
use thiserror::Error;

use crate::classify::Kind;
use crate::model::{Batch, ChangeProposal, Status};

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
    #[error("propose: {0} is held. Try again")]
    Held(String),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Refused(E),
}

/// Held while one decision reads the batch, applies its diff and records it, so two never apply the same proposal. It is not the
/// batch's own lock: the agent can still write meanwhile.
///
/// # Errors
///
/// Another decision holds it past the wait.
pub fn lock_decisions(meta: &Path, ws: &str) -> Result<StateLock, String> {
    let lock_file = PathBuf::from(format!("{}.decide.lock", batch_path(meta, ws).display()));

    StateLock::acquire(&lock_file, LockPolicy::default(), &SystemPace)
        .map_err(|held| format!("another decision is running ({held})"))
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

    let lock_file = PathBuf::from(format!("{}.lock", file.display()));
    let guard = StateLock::acquire(&lock_file, LockPolicy::default(), &SystemPace)
        .map_err(|held| UpdateError::Held(format!("{} ({held})", lock_file.display())))?;

    let outcome = change(read_batch(meta, ws))
        .map_err(UpdateError::Refused)
        .and_then(|next| {
            let body = serde_json::to_string(&next).map_err(io::Error::other)?;

            write_atomic_mode(&file, body.as_bytes(), 0o600).map_err(io::Error::other)?;

            Ok(next)
        });

    drop(guard);

    outcome
}
