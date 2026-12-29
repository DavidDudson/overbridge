//! Reopening an orchestration tab missing from the running session.
//!
//! Every keeper calls this, so a per-tab lock picks one owner, which checks again under it and holds it until
//! the multiplexer lists the new tab, so no second copy opens.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_mux::TabFocus;

use crate::failure::Failure;
use crate::layout::{ORCHESTRATION, orchestration_spec};
use crate::{Ctx, Session};

/// A reopen lock older than this belongs to a keeper that died holding it.
const LOCK_STALE: Duration = Duration::from_secs(30);

/// How long the lock holder waits for the multiplexer to list the reopened tab before letting go, and how often it looks.
const APPEAR_WAIT: Duration = Duration::from_secs(2);
const APPEAR_POLL: Duration = Duration::from_millis(100);

fn lock_path(meta: &Path, tab: &str) -> PathBuf {
    meta.join("orchestration")
        .join(format!("{tab}.reopen.lock"))
}

fn is_stale(path: &Path) -> bool {
    // removed between the failed open and the stat: free to take
    std::fs::metadata(path)
        .and_then(|found| found.modified())
        .map_or(true, |modified| {
            SystemTime::now()
                .duration_since(modified)
                .is_ok_and(|age| age > LOCK_STALE)
        })
}

/// Take the reopen lock of `tab`, or none when another keeper holds a live one.
fn take_lock(meta: &Path, tab: &str, retry: bool) -> Result<bool, Failure> {
    let path = lock_path(meta, tab);

    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|fault| Failure::say(format!("{}: {fault}", folder.display())))?;
    }

    match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(_file) => Ok(true),
        Err(fault) if fault.kind() == std::io::ErrorKind::AlreadyExists => {
            if !retry || !is_stale(&path) {
                return Ok(false);
            }
            if let Some(aside) = ob_fs::set_stale_aside(&path, is_stale)
                .map_err(|fault| Failure::say(format!("{}: {fault}", path.display())))?
            {
                drop(std::fs::remove_file(aside));
            }

            take_lock(meta, tab, false)
        }
        Err(fault) => Err(Failure::say(format!("{}: {fault}", path.display()))),
    }
}

/// Open `tab` at `index`, then focus the tab the user was on. Whether the multiplexer opened it.
fn reopen(
    ctx: &Ctx<'_>,
    mux: &dyn Session,
    tab: &str,
    index: usize,
    own_pane: Option<&str>,
) -> Result<bool, Failure> {
    let focused = mux.current_tab();
    let spec = orchestration_spec(ctx, tab, own_pane)?;

    if !mux.open_tab(&spec, TabFocus::Foreground).ok {
        return Ok(false);
    }
    // a new tab is appended and focused, so walk it to its slot at the front
    mux.move_tab(tab, index);

    if let Some(back) = focused.filter(|name| name != tab) {
        mux.go_to_tab(&back, None);
    }

    Ok(true)
}

fn wait_for_tab(mux: &dyn Session, tab: &str, pace: &dyn ob_fs::Pace) {
    let mut waited = Duration::ZERO;

    while waited < APPEAR_WAIT && !mux.tabs().iter().any(|name| name == tab) {
        pace.pause(APPEAR_POLL);
        waited = waited.saturating_add(APPEAR_POLL);
    }
}

/// Reopen orchestration tabs missing from the caller's `tabs`; returns those reopened. An empty list (outside
/// a session, or a failed query) does nothing.
pub(crate) fn ensure_orchestration_tabs(
    ctx: &Ctx<'_>,
    mux: &dyn Session,
    tabs: &[String],
    pace: &dyn ob_fs::Pace,
) -> Result<Vec<String>, Failure> {
    let mut opened = Vec::new();

    if tabs.is_empty() {
        return Ok(opened);
    }
    let meta = ctx.env.meta();

    for (index, (tab, own_pane)) in ORCHESTRATION.iter().enumerate() {
        if tabs.iter().any(|name| name == tab) || !take_lock(&meta, tab, true)? {
            continue;
        }
        let now = mux.tabs();
        let done = if now.is_empty() || now.iter().any(|name| name == tab) {
            Ok(false)
        } else {
            reopen(ctx, mux, tab, index, *own_pane)
        };

        if matches!(done, Ok(true)) {
            wait_for_tab(mux, tab, pace);
            opened.push((*tab).to_owned());
        }
        drop(std::fs::remove_file(lock_path(&meta, tab)));
        done?;
    }

    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_live_lock_is_not_taken_and_a_stale_one_is() {
        let dir = tempfile::tempdir().expect("dir");

        assert_eq!(take_lock(dir.path(), "@work", true).ok(), Some(true));
        assert_eq!(take_lock(dir.path(), "@work", true).ok(), Some(false));

        let old = SystemTime::now() - Duration::from_secs(120);
        let file = std::fs::File::options()
            .write(true)
            .open(lock_path(dir.path(), "@work"))
            .expect("lock");
        file.set_modified(old).expect("age");

        assert_eq!(take_lock(dir.path(), "@work", true).ok(), Some(true));
    }
}
