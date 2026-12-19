//! The order of the list (`sortEntries` of `src/sidebar.ts`, `sortBy` of `src/sort-mode.ts`).

use std::cmp::Ordering;

use ob_cli::natural;

use crate::entry::{Entry, Section};
use crate::lane::{Lane, lane_of, wants_you};

/// How the list is ordered: a built-in mode, or a decorator's sort values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarSort {
    Alpha,
    Status,
    Age,
    Decor(String),
}

impl SidebarSort {
    /// The mode named `text` (`alpha`, `status`, `age` or `decor:<id>`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "alpha" => Some(Self::Alpha),
            "status" => Some(Self::Status),
            "age" => Some(Self::Age),
            other => other
                .strip_prefix("decor:")
                .map(|id| Self::Decor(id.to_owned())),
        }
    }
}

/// `naturalSort`: numbers by value. A name `natural::compare` cannot judge (not ASCII letters, digits, `-`, `_` or `.`)
/// orders by its bytes, where TypeScript used the locale's collation.
fn by_name(left: &str, right: &str) -> Ordering {
    if natural::judgeable(left) && natural::judgeable(right) {
        natural::compare(left, right)
    } else {
        left.cmp(right)
    }
}

/// Where a card sorts by status: the agents that want you first, then busy, then the rest.
fn status_rank(entry: &Entry) -> u8 {
    if entry.failed() {
        0
    } else if wants_you(entry) {
        1
    } else if entry
        .state
        .as_ref()
        .is_some_and(|state| state.as_str() == "busy")
    {
        2
    } else {
        3
    }
}

/// Old first; a card with no start time last.
fn by_since(left: &Entry, right: &Entry) -> Ordering {
    left.since
        .unwrap_or(f64::INFINITY)
        .total_cmp(&right.since.unwrap_or(f64::INFINITY))
}

fn by_decor(id: &str, left: &Entry, right: &Entry) -> Ordering {
    let value = |entry: &Entry| {
        entry
            .decor
            .as_ref()
            .and_then(|decor| decor.sort.get(id))
            .copied()
            .unwrap_or(f64::INFINITY)
    };

    value(left)
        .total_cmp(&value(right))
        .then_with(|| by_name(&left.tab, &right.tab))
}

fn order_by(items: &mut [Entry], mode: &SidebarSort) {
    match mode {
        SidebarSort::Alpha => items.sort_by(|left, right| by_name(&left.tab, &right.tab)),
        SidebarSort::Status => items.sort_by(|left, right| {
            status_rank(left)
                .cmp(&status_rank(right))
                .then_with(|| by_name(&left.tab, &right.tab))
        }),
        SidebarSort::Age => items.sort_by(|left, right| {
            by_since(left, right).then_with(|| by_name(&left.tab, &right.tab))
        }),
        SidebarSort::Decor(id) => items.sort_by(|left, right| by_decor(id, left, right)),
    }
}

/// The orchestration tabs as they are, then the workspaces in their groups, each ordered by `mode`.
#[must_use]
pub fn sort_entries(list: &[Entry], mode: &SidebarSort) -> Vec<Entry> {
    let mut sorted: Vec<Entry> = list
        .iter()
        .filter(|entry| entry.section == Section::Orchestration)
        .cloned()
        .collect();

    for lane in Lane::ORDER {
        let mut group: Vec<Entry> = list
            .iter()
            .filter(|entry| lane_of(entry) == Some(lane))
            .cloned()
            .collect();

        order_by(&mut group, mode);
        sorted.extend(group);
    }

    sorted
}
