//! What a PR list draws besides its rows: the cursor, the size, the clock and the facts the host reads from the machine.

use std::collections::{HashMap, HashSet};

use ob_decor::ListDecor;

/// How a PR on the list is watched: triggers fire, the user paused it, or its nudges are flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMark {
    Watching,
    Paused,
    Stuck,
}

/// What the watch did with a PR (`WatchEntry`), as far as the list shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchEntry {
    /// When the PR was first watched (ISO).
    pub since: String,
    /// When the user paused it (ISO).
    pub paused: Option<String>,
    /// Why the last delivery failed, and when (ISO).
    pub failure: Option<String>,
    pub failed_at: Option<String>,
    /// When a trigger last fired (ISO), and what it was.
    pub fired_at: Option<String>,
    pub fired_for: Option<String>,
}

/// The watch part of a view: marks by URL, when the watch last ran, and each watched row's entry in list order.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    pub marks: HashMap<String, WatchMark>,
    pub checked_at: Option<i64>,
    pub entries: Vec<(String, WatchEntry)>,
}

/// The overbridge workspace behind one PR, as its row shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WsCell {
    pub ws: String,
    /// The hotkey number the sidebar shows; none for an iceboxed or removed workspace.
    pub digit: Option<u64>,
    /// The agent's state, and the glyph for it.
    pub state: Option<String>,
    pub glyph: String,
    pub iceboxed: bool,
    /// The watch removed the workspace and recreates it when a trigger fires.
    pub asleep: bool,
    /// The agent's current turn was started by the watch.
    pub watch_turn: bool,
}

/// What a view needs to draw.
#[derive(Debug, Clone, Copy)]
pub struct ViewState<'view> {
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub message: &'view str,
    pub now_ms: i64,
    /// URLs of the rows silenced now.
    pub silenced: &'view HashSet<String>,
    pub watch: Option<&'view Watch>,
    /// The workspace behind each row's PR, by URL.
    pub workspaces: &'view HashMap<String, WsCell>,
    /// The root config's bindings for the pane, as a legend fragment.
    pub bound: &'view str,
    pub decor: Option<&'view ListDecor>,
}
