//! What the hook keeps for a turn: the worktree trees at its start and end (`snapshot`), the ring of recent turns
//! (`ring`), the cached raw diff of each (`diffcache`), and the token and context reads of the transcript lines a turn
//! appended (`usage`, `context`). Ports `src/turn-snapshot.ts`, `src/turn-diff-cache.ts`, `src/usage.ts` and
//! `src/context-track.ts`; the files it writes are the ones the TypeScript code reads, and the other way round.

pub mod context;
pub mod diffcache;
mod gitexec;
mod js;
pub mod ring;
pub mod snapshot;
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
