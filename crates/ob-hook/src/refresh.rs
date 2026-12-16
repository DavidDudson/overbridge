//! The top panel's cache: when it is stale and who refreshes it (`cacheStale`, `claimRefresh`, `startRefresh` of `src/agent-hook.ts`).

use std::fs;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::SystemTime;

use crate::util::plain_dir;

/// The cache is refreshed when older than this.
const REFRESH_AFTER_MS: u64 = 60_000;

/// A second refresh is not started within this window of the last start.
const REFRESH_LOCK_MS: u64 = 30_000;

/// Milliseconds since `path` changed, `u64::MAX` when it is not there.
fn age_ms(path: &Path, now: u64) -> u64 {
    fs::metadata(path)
        .and_then(|modified_meta| modified_meta.modified())
        .ok()
        .and_then(|modified_at| modified_at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .map_or(u64::MAX, |modified_meta| now.saturating_sub(modified_meta))
}

/// Whether the top-panel cache of `ws` is old enough to refresh.
pub(crate) fn cache_stale(meta: &Path, ws: &str, now: u64) -> bool {
    age_ms(&meta.join("top").join(format!("{ws}.json")), now) >= REFRESH_AFTER_MS
}

/// True when the cache is stale and nobody started a refresh recently; claims it by touching the lock file.
pub(crate) fn claim(meta: &Path, ws: &str, now: u64) -> bool {
    if !cache_stale(meta, ws, now) {
        return false;
    }

    let dir = meta.join("top");
    let lock = dir.join(format!("{ws}.refresh"));

    if age_ms(&lock, now) < REFRESH_LOCK_MS {
        return false;
    }

    plain_dir(&dir).and_then(|()| fs::write(&lock, "")).is_ok()
}

/// Start `top refresh --ws <ws>` with the TypeScript CLI, detached, from the home folder.
pub fn spawn(self_cmd: &[String], ws: &str, home: &Path) {
    let Some((program, args)) = self_cmd.split_first() else {
        return;
    };

    drop(
        Command::new(program)
            .args(args)
            .args(["top", "refresh", "--ws", ws])
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_cache_is_stale_and_one_claim_wins_per_window() {
        let meta = tempfile::tempdir().unwrap();
        let now = u64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();

        assert!(cache_stale(meta.path(), "w", now), "no cache file");
        assert!(claim(meta.path(), "w", now), "first claim");
        assert!(!claim(meta.path(), "w", now), "the lock is fresh");
    }

    #[test]
    fn a_fresh_cache_is_not_refreshed() {
        let meta = tempfile::tempdir().unwrap();
        let now = u64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();

        fs::create_dir_all(meta.path().join("top")).unwrap();
        fs::write(meta.path().join("top/w.json"), "{}").unwrap();
        assert!(!cache_stale(meta.path(), "w", now));
        assert!(!claim(meta.path(), "w", now));
    }
}
