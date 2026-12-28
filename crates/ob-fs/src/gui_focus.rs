//! How a command outside tmux moves the window: the window records what it shows, a command records what it asks for.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::liveness::pid_alive;
use crate::{FsError, write_json};

const SHOWN: &str = "gui-current.json";

/// The file `obd` watches for the window.
pub const ASKED: &str = "gui-focus.json";

/// A workspace a command asked the window to show, and when, so one ask is told from the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub ws: String,
    pub at: u64,
}

fn read<Item: for<'de> Deserialize<'de>>(path: &Path) -> Option<Item> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Each open window's workspace, by pid, the last one to change at the end.
fn windows(meta: &Path) -> Map<String, Value> {
    read(&meta.join(SHOWN)).unwrap_or_default()
}

fn alive(pid: &str) -> bool {
    pid.parse().is_ok_and(pid_alive)
}

/// Records that the window of this process shows `ws`.
///
/// # Errors
/// When the file cannot be written.
pub fn show(meta: &Path, ws: Option<&str>) -> Result<(), FsError> {
    let own = std::process::id().to_string();
    let mut open = windows(meta);

    open.retain(|pid, _| *pid != own && alive(pid));
    open.insert(own, ws.map_or(Value::Null, Value::from));

    write_json(&meta.join(SHOWN), &open)
}

/// What the window that changed last shows; None when no window is open.
#[must_use]
pub fn shown(meta: &Path) -> Option<Option<String>> {
    windows(meta)
        .iter()
        .rev()
        .find(|(pid, _)| alive(pid))
        .map(|(_, ws)| ws.as_str().map(str::to_owned))
}

/// # Errors
/// When the file cannot be written.
pub fn ask(meta: &Path, ws: &str, at: u64) -> Result<(), FsError> {
    let asked = Asked {
        ws: ws.to_owned(),
        at,
    };

    write_json(&meta.join(ASKED), &asked)
}

#[must_use]
pub fn asked(meta: &Path) -> Option<Asked> {
    read(&meta.join(ASKED))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Asked, ask, asked, show, shown};

    #[test]
    fn a_window_and_an_ask_read_back_and_a_dead_window_shows_nothing() {
        let dir = tempfile::tempdir().expect("tmp");
        let meta = dir.path();
        let before = shown(meta);

        show(meta, Some("w1")).expect("shown");
        ask(meta, "w2", 7).expect("asked");
        let live = (shown(meta), asked(meta));
        std::fs::write(meta.join("gui-current.json"), r#"{"0":"w1"}"#).expect("write");

        assert_eq!(
            (before, live, shown(meta)),
            (
                None,
                (
                    Some(Some("w1".to_owned())),
                    Some(Asked {
                        ws: "w2".to_owned(),
                        at: 7
                    })
                ),
                None
            )
        );
    }

    #[test]
    fn closing_the_window_that_changed_last_leaves_the_other_one_shown() {
        let dir = tempfile::tempdir().expect("tmp");
        let meta = dir.path();
        let both = format!(r#"{{"{}":"w1","0":"w2"}}"#, std::process::id());

        std::fs::write(meta.join("gui-current.json"), both).expect("write");

        assert_eq!(shown(meta), Some(Some("w1".to_owned())));
    }
}
