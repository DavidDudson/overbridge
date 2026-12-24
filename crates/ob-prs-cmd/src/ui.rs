//! What a PR list draws besides its rows.

use std::collections::{HashMap, HashSet};

use ob_decor::ListDecor;

/// Triggers fire, the user paused it, or its nudges are flagged (`Stuck`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMark {
    Watching,
    Paused,
    Stuck,
}

/// The part of `WatchEntry` the list shows; times are ISO.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchEntry {
    pub since: String,
    pub paused: Option<String>,
    pub failure: Option<String>,
    pub failed_at: Option<String>,
    /// ISO.
    pub fired_at: Option<String>,
    pub fired_for: Option<String>,
}

/// Marks by URL, the last run, and each watched row's entry in list order.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    pub marks: HashMap<String, WatchMark>,
    pub checked_at: Option<i64>,
    pub entries: Vec<(String, WatchEntry)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WsCell {
    pub ws: String,
    /// None for an iceboxed or removed workspace.
    pub digit: Option<u64>,
    /// The agent's state.
    pub state: Option<String>,
    pub glyph: String,
    pub iceboxed: bool,
    /// The watch removed the workspace and recreates it when a trigger fires.
    pub asleep: bool,
    /// The watch started the current turn.
    pub watch_turn: bool,
}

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
