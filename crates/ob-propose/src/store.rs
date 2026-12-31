//! `<meta>/propose/<ws>.json`. The agent and the review pane both write it, so every change is a read-modify-write
//! under
//! `ob_fs::StateLock`, written by atomic rename.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, StateLock, SystemPace, write_atomic_mode};

use serde_json::Value;
use thiserror::Error;

use crate::classify::Kind;
use crate::model::{Batch, ChangeProposal, ReplyTarget, Status};

fn batch_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("propose").join(format!("{ws}.json"))
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn whole(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

/// None when a field is missing or of the wrong kind.
fn proposal_of(value: &Value) -> Option<ChangeProposal> {
    value.as_object()?;

    let kind = Kind::parse_word(&text(value, "kind")?)?;
    let reply = value.get("reply").and_then(|stored| {
        Some(ReplyTarget {
            thread: text(stored, "thread")?,
            body: text(stored, "body")?,
            holds: stored
                .get("holds")
                .and_then(Value::as_bool)
                .unwrap_or_default(),
            seen: stored
                .get("seen")
                .and_then(|seen| serde_json::from_value(seen.clone()).ok())?,
        })
    });

    if (kind == Kind::Reply) != reply.is_some() {
        return None;
    }

    Some(ChangeProposal {
        id: whole(value, "id")?,
        dir: text(value, "dir")?,
        file: text(value, "file")?,
        kind,
        why: text(value, "why")?,
        diff: text(value, "diff")?,
        applied: value.get("applied").and_then(Value::as_bool) == Some(true),
        status: Status::parse_word(&text(value, "status")?)?,
        rev: whole(value, "rev")?,
        note: text(value, "note"),
        reported: value.get("reported").and_then(Value::as_bool),
        error: text(value, "error"),
        reply,
    })
}

fn pid_of(value: &Value, key: &str) -> Option<u32> {
    whole(value, key).and_then(|number| u32::try_from(number).ok())
}

/// Empty when `raw` is not a batch.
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

/// Empty when there is none or it does not read.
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

/// Held across read, apply and record so two never apply the same proposal; not the batch's lock, so the agent can
/// still write.
///
/// # Errors
/// Another decision holds it past the wait.
pub fn lock_decisions(meta: &Path, ws: &str) -> Result<StateLock, String> {
    let lock_file = PathBuf::from(format!("{}.decide.lock", batch_path(meta, ws).display()));

    StateLock::acquire(&lock_file, LockPolicy::default(), &SystemPace)
        .map_err(|held| format!("another decision is running ({held})"))
}

/// Applies `change` to the stored batch, writes and returns the result. A refusal writes nothing.
///
/// # Errors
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

    let before = read_batch(meta, ws);
    let outcome = change(before.clone())
        .map_err(UpdateError::Refused)
        .and_then(|next| {
            let body = serde_json::to_string(&next).map_err(io::Error::other)?;

            write_atomic_mode(&file, body.as_bytes(), 0o600).map_err(io::Error::other)?;
            crate::outcome::keep(meta, ws, &before, &next);

            Ok(next)
        });

    drop(guard);

    outcome
}
