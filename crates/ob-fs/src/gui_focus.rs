//! How a command outside tmux moves the window: the window records what it shows, a command records what it asks for.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::liveness::pid_alive;
use crate::{FsError, write_json};

const SHOWN: &str = "gui-current.json";

/// The file `obd` watches for the window.
pub const ASKED: &str = "gui-focus.json";

#[derive(Debug, Serialize, Deserialize)]
struct Shown {
    pid: u32,
    ws: Option<String>,
}

/// A workspace a command asked the window to show, and when, so one ask is told from the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub ws: String,
    pub at: u64,
}

fn read<Item: for<'de> Deserialize<'de>>(path: &Path) -> Option<Item> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Records that the window of this process shows `ws`.
///
/// # Errors
/// When the file cannot be written.
pub fn show(meta: &Path, ws: Option<&str>) -> Result<(), FsError> {
    let shown = Shown {
        pid: std::process::id(),
        ws: ws.map(str::to_owned),
    };

    write_json(&meta.join(SHOWN), &shown)
}

/// What the open window shows; None when no window is open.
#[must_use]
pub fn shown(meta: &Path) -> Option<Option<String>> {
    read::<Shown>(&meta.join(SHOWN))
        .filter(|found| pid_alive(found.pid))
        .map(|found| found.ws)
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
        std::fs::write(meta.join("gui-current.json"), r#"{"pid":0,"ws":"w1"}"#).expect("write");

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
}
