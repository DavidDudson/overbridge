//! The pieces of the Pull Requests pane that hold no logic of their own: its two lists, the key table and the table names.

use std::cell::Cell;

use crate::checklist::{Held, ReviewEvent};
use crate::host::Cache;
use crate::keys::{Nav, Table};
use crate::prs_view::PRS_CHROME;
use crate::reviews::CHROME as REVIEWS_CHROME;

pub(crate) const fn chrome(table: Table) -> usize {
    match table {
        Table::Prs => PRS_CHROME,
        Table::Reviews => REVIEWS_CHROME,
    }
}

pub(crate) const fn name(table: Table) -> &'static str {
    match table {
        Table::Prs => "prs",
        Table::Reviews => "reviews",
    }
}

pub(crate) const fn other(table: Table) -> Table {
    match table {
        Table::Prs => Table::Reviews,
        Table::Reviews => Table::Prs,
    }
}

/// One table of the pane: its rows, cursor, scroll, footer and the refresh running for it.
#[derive(Debug)]
pub(crate) struct List {
    pub(crate) cache: Cache,
    pub(crate) selected: usize,
    pub(crate) offset: Cell<usize>,
    pub(crate) message: String,
    /// What the last action said; it outlives the refresh that follows, until the next key.
    pub(crate) note: String,
    pub(crate) busy: bool,
    pub(crate) started_ms: i64,
    pub(crate) force_next: bool,
}

impl List {
    pub(crate) fn new(cache: Cache) -> Self {
        let message = cache
            .error
            .as_ref()
            .map_or_else(String::new, |error| format!("error: {error}"));

        Self {
            cache,
            selected: 0,
            offset: Cell::new(0),
            message,
            note: String::new(),
            busy: false,
            started_ms: 0,
            force_next: false,
        }
    }
}

/// What the pane does once the run it started has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    /// The change shows up in the list only after a full read.
    Refresh,
    ReadFacts,
}

/// What waits for [`Pane::work`], which runs after the screen says why it waits.
#[derive(Debug)]
pub(crate) struct Send {
    pub(crate) ws: String,
    pub(crate) event: ReviewEvent,
    pub(crate) with_comments: bool,
    pub(crate) confirmed: Held,
}

/// An action of the pane's key table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Move(Nav),
    NextTable,
    Expand,
    Enter,
    Open,
    Silence,
    Refresh,
    Quit,
    View,
    Post,
    Approve,
    Dismiss,
    Sort,
}

/// The action `key` means in `table`, when the table supports it.
pub(crate) fn act_of(table: Table, key: &str) -> Option<Act> {
    let shared = match key {
        "j" | "down" => Act::Move(Nav::Down),
        "k" | "up" => Act::Move(Nav::Up),
        "g" => Act::Move(Nav::Top),
        "G" => Act::Move(Nav::Bottom),
        "enter" => Act::Enter,
        " " => Act::Expand,
        "tab" => Act::NextTable,
        "o" => Act::Open,
        "x" => Act::Silence,
        "r" => Act::Refresh,
        "q" | "ctrl-c" => Act::Quit,
        _ => return reviews_only(table, key),
    };

    Some(shared)
}

pub(crate) fn reviews_only(table: Table, key: &str) -> Option<Act> {
    if table != Table::Reviews {
        return None;
    }

    match key {
        "v" => Some(Act::View),
        "P" => Some(Act::Post),
        "A" => Some(Act::Approve),
        "X" => Some(Act::Dismiss),
        "s" => Some(Act::Sort),
        _ => None,
    }
}
