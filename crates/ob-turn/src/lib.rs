//! What the hook keeps for a turn.

pub mod category;
pub mod closed;
pub mod context;
pub mod diffcache;
mod gitexec;
mod js;
pub mod ring;
pub mod snapshot;
pub mod timeline;
pub mod usage;

use std::time::{SystemTime, UNIX_EPOCH};

#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|dir| i64::try_from(dir.as_millis()).ok())
        .unwrap_or(0)
}
