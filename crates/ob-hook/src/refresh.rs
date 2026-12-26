//! The top panel's cache: when it is stale and who refreshes it.

use std::fs;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::SystemTime;

use crate::util::plain_dir;

const REFRESH_EVERY_MS: u64 = 60_000;

/// Milliseconds since `path` changed, `u64::MAX` when it is not there.
fn age_ms(path: &Path, now: u64) -> u64 {
    fs::metadata(path)
        .and_then(|modified_meta| modified_meta.modified())
        .ok()
        .and_then(|modified_at| modified_at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .map_or(u64::MAX, |modified_meta| now.saturating_sub(modified_meta))
}

pub(crate) fn claim(meta: &Path, ws: &str, now: u64) -> bool {
    let dir = meta.join("top-refresh");
    let stamp = dir.join(ws);

    if age_ms(&stamp, now) < REFRESH_EVERY_MS {
        return false;
    }

    plain_dir(&dir).and_then(|()| fs::write(&stamp, "")).is_ok()
}

/// Start `top refresh --ws <ws>`, detached, from the home folder.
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
    fn one_claim_wins_per_window() {
        let meta = tempfile::tempdir().unwrap();
        let now = u64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();

        let claims = [now, now, now + 61_000].map(|at| claim(meta.path(), "w", at));

        assert_eq!(claims, [true, false, true]);
    }
}
