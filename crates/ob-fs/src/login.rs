//! The Claude login outage record: `<meta>/login-expired/<ws>` per agent whose turn failed to authenticate.
//!
//! The login is the machine's, so one failed agent holds every wake until a login works again. Nothing here reads a credential.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::inbox::{self, Once};
use crate::lock::Pace;

const CATEGORY: &str = "login";

/// The hidden files beside the workspace ones.
const NOTIFIED: &str = ".notified";
const BASELINE: &str = ".baseline";

fn dir(meta: &Path) -> PathBuf {
    meta.join("login-expired")
}

/// The workspaces whose agent failed to authenticate, in name order.
#[must_use]
pub fn waiting(meta: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir(meta)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();

    names
}

/// Whether the login is known to be expired.
#[must_use]
pub fn expired(meta: &Path) -> bool {
    !waiting(meta).is_empty()
}

/// Record that `ws`'s agent could not authenticate.
///
/// # Errors
///
/// When the record cannot be written.
pub fn report(meta: &Path, ws: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir(meta))?;
    fs::write(dir(meta).join(ws), "")
}

/// Drop `ws`'s record: its session ended or it was removed. With none left the outage is over.
pub fn forget(meta: &Path, ws: &str) {
    drop(fs::remove_file(dir(meta).join(ws)));

    if waiting(meta).is_empty() {
        drop(fs::remove_dir_all(dir(meta)));
    }
}

/// True once per outage, for the one notice the user gets.
#[must_use]
pub fn claim_notice(meta: &Path) -> bool {
    fs::File::create_new(dir(meta).join(NOTIFIED)).is_ok()
}

/// The login status first seen during this outage.
#[must_use]
pub fn baseline(meta: &Path) -> Option<String> {
    fs::read_to_string(dir(meta).join(BASELINE)).ok()
}

/// Keep the first status seen.
///
/// # Errors
///
/// When it cannot be written.
pub fn set_baseline(meta: &Path, status: &str) -> std::io::Result<()> {
    fs::write(dir(meta).join(BASELINE), status)
}

/// End the outage and tell each waiting agent through its inbox as `sender`; the workspaces told. Only one caller wins.
pub fn recover(meta: &Path, sender: &str, pace: &impl Pace) -> Vec<String> {
    let names = waiting(meta);

    if names.is_empty() {
        return names;
    }
    // renamed away first: an agent woken below may fail again and start a new outage
    let done = meta.join(format!("login-expired.0.{}.tmp", std::process::id()));

    if crate::move_path(&dir(meta), &done).is_err() {
        return Vec::new();
    }
    let at = pace
        .now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let id = format!("{CATEGORY}:{at}");
    let once = Once {
        id: &id,
        category: CATEGORY,
        priority: inbox::priority_of(CATEGORY).unwrap_or(0),
        summary: "the Claude login works again: continue where your last turn failed",
        body: "",
        sender,
    };

    for name in &names {
        let _stored = inbox::push_once(meta, name, &once, pace);
    }
    drop(fs::remove_dir_all(done));

    names
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::lock::SystemPace;

    #[test]
    fn an_outage_is_noticed_once_and_recovery_wakes_each_waiting_workspace() {
        let meta = tempfile::tempdir().unwrap();
        let meta = meta.path();
        assert!(!expired(meta));
        report(meta, "b").unwrap();
        report(meta, "a").unwrap();

        assert_eq!([claim_notice(meta), claim_notice(meta)], [true, false]);
        assert_eq!(recover(meta, "watch", &SystemPace), ["a", "b"]);
        assert!(!expired(meta));
        assert!(inbox::has_unread(meta, "a") && inbox::has_unread(meta, "b"));
        assert_eq!(recover(meta, "watch", &SystemPace), Vec::<String>::new());
    }

    #[test]
    fn forgetting_the_last_workspace_ends_the_outage() {
        let meta = tempfile::tempdir().unwrap();
        let meta = meta.path();
        report(meta, "a").unwrap();
        report(meta, "b").unwrap();
        assert!(claim_notice(meta));

        forget(meta, "a");
        assert!(expired(meta));
        forget(meta, "b");
        assert!(!expired(meta));
        report(meta, "c").unwrap();
        assert!(claim_notice(meta));
    }
}
