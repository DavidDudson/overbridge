//! What the hook keeps for a turn: the worktree trees at its start and end (`snapshot`), the ring of recent turns
//! (`ring`), the cached raw diff of each (`diffcache`), and the token and context reads of the transcript lines a turn
//! appended (`usage`, `context`). `timeline` joins the ring with the
//! workspace's history, and `category` says what each turn was doing. The files it writes are the ones the TypeScript code reads, and the other way round.

pub mod category;
pub mod context;
pub mod diffcache;
mod gitexec;
mod js;
pub mod ring;
pub mod snapshot;
pub mod timeline;
pub mod usage;

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the epoch, as `Date.now()`.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|dir| i64::try_from(dir.as_millis()).ok())
        .unwrap_or(0)
}
