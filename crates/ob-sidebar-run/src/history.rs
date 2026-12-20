//! The tabs visited from the sidebar, like a browser's (`src/sidebar-history.ts`): the pure moves, and the session's file.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};

use ob_fs::{read_json, write_json};
use ob_sidebar::Travel;
use serde::{Deserialize, Serialize};

/// How many tabs the history keeps each way.
const LIMIT: usize = 50;

/// The tabs visited from the sidebar: `back` ends with the most recent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub back: Vec<String>,
    pub forward: Vec<String>,
}

/// Where a move led: the history after it, and the tab to go to when there was one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Travelled {
    pub history: History,
    pub target: Option<String>,
}

fn capped(mut tabs: Vec<String>, add: &str) -> Vec<String> {
    tabs.push(add.to_owned());

    let over = tabs.len().saturating_sub(LIMIT);

    tabs.split_off(over)
}

/// Leaving `leaving` for a tab picked any way but ← and →, which drops the forward list.
#[must_use]
pub fn visit(history: &History, leaving: &str) -> History {
    History {
        back: capped(history.back.clone(), leaving),
        forward: Vec::new(),
    }
}

/// ← or → from `here`: the nearest tab that way that is still `open` and not `here`.
///
/// Gives the history after moving to it. Closed tabs passed over are dropped. No target when none is left, with the history unchanged.
#[must_use]
pub fn travel<S: BuildHasher>(
    history: &History,
    way: Travel,
    here: &str,
    open: &HashSet<String, S>,
) -> Travelled {
    let (from, to) = match way {
        Travel::Back => (&history.back, &history.forward),
        Travel::Forward => (&history.forward, &history.back),
    };
    let Some(index) = from
        .iter()
        .rposition(|tab| tab != here && open.contains(tab))
    else {
        return Travelled {
            history: history.clone(),
            target: None,
        };
    };
    let rest: Vec<String> = from.iter().take(index).cloned().collect();
    let other = capped(to.clone(), here);
    let moved = match way {
        Travel::Back => History {
            back: rest,
            forward: other,
        },
        Travel::Forward => History {
            back: other,
            forward: rest,
        },
    };

    Travelled {
        history: moved,
        target: from.get(index).cloned(),
    }
}

/// The session's file under the meta folder; a session name is escaped so it stays one path part.
fn file_of(meta: &Path, session: &str) -> PathBuf {
    let name: String = session
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect();

    meta.join("sidebar-history").join(format!("{name}.json"))
}

/// The session's history; empty when there is none or the file is not a valid one.
#[must_use]
pub fn read_history(meta: &Path, session: &str) -> History {
    read_json::<History>(&file_of(meta, session))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Save `after`, then `go`. The next tab's sidebar may take a key the moment it has focus, so the history is saved first;
/// when `go` fails the history goes back to `before`.
pub fn move_with_history(
    meta: &Path,
    session: &str,
    before: &History,
    after: &History,
    go: impl FnOnce() -> bool,
) -> bool {
    let file = file_of(meta, session);

    if let Some(folder) = file.parent() {
        // a folder that cannot be made fails the save below, which costs only the way back
        let _made = std::fs::create_dir_all(folder);
    }

    // a history that cannot be saved only costs the way back
    let _saved = write_json(&file, after);
    let moved = go();

    if !moved {
        let _restored = write_json(&file, before);
    }

    moved
}
