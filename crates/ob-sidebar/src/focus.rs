//! The focused view (`focusEntries`, `arrangeEntries` of `src/sidebar.ts`).

use crate::entry::Entry;
use crate::lane::{Lane, lane_of};
use crate::sort::{Grouping, SidebarSort, sort_entries};

/// The groups the focused view keeps: what wants you, what has stopped, and review environments.
const FOCUS_LANES: [Lane; 4] = [
    Lane::NeedsYou,
    Lane::LocalReview,
    Lane::Stopped,
    Lane::Reviews,
];

/// `list` without the workspaces that are working, checking, waiting or watching. Orchestration tabs and `keep` (the pane's
/// own tab, so the list never loses its place) stay.
#[must_use]
pub fn focus_entries(list: &[Entry], keep: Option<&str>) -> Vec<Entry> {
    list.iter()
        .filter(|entry| {
            lane_of(entry)
                .is_none_or(|lane| keep == Some(entry.tab.as_str()) || FOCUS_LANES.contains(&lane))
        })
        .cloned()
        .collect()
}

/// The list the sidebar draws, and how many workspaces the focused view left out of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Arranged {
    pub list: Vec<Entry>,
    pub hidden: usize,
}

/// `list` ordered by `mode`, under `grouping`'s groups when set, trimmed by `focus_entries` when `focused`.
#[must_use]
pub fn arrange_entries(
    list: &[Entry],
    mode: &SidebarSort,
    focused: bool,
    keep: Option<&str>,
    grouping: Option<&Grouping>,
) -> Arranged {
    let sorted = sort_entries(list, mode, grouping);
    let shown = if focused {
        focus_entries(&sorted, keep)
    } else {
        sorted.clone()
    };

    Arranged {
        hidden: sorted.len().saturating_sub(shown.len()),
        list: shown,
    }
}
