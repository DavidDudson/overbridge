//! Browser-like history of the tabs visited from the sidebar: the pure moves and the session's file.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};

use ob_fs::{read_json, write_json};
use ob_sidebar::Travel;
use serde::{Deserialize, Serialize};

/// Tabs kept each way.
const LIMIT: usize = 50;

/// `back` ends with the most recent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub back: Vec<String>,
    pub forward: Vec<String>,
}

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

/// Leaving by any route but the ← and → keys drops the forward list.
#[must_use]
pub fn visit(history: &History, leaving: &str) -> History {
    History {
        back: capped(history.back.clone(), leaving),
        forward: Vec::new(),
    }
}

/// ← or → from `here` to the nearest tab that way that is `open` and not `here`.
///
/// Closed tabs passed over are dropped. With no target, the history is unchanged.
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

/// The session name is escaped to stay one path part.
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

/// Empty when the file is missing or invalid.
#[must_use]
pub fn read_history(meta: &Path, session: &str) -> History {
    read_json::<History>(&file_of(meta, session))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Saves `after` before `go`, since the next tab's sidebar may take a key as soon as it has focus; a failed `go` restores `before`.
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
