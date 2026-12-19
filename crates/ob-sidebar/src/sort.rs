//! The order of the list (`sortEntries` of `src/sidebar.ts`, `sortBy` of `src/sort-mode.ts`).

use std::cmp::Ordering;

use ob_cli::natural;
use ob_proto::agent::AgentState;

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
    /// What the sort is called in the Workspaces title.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Alpha => "a-z".to_owned(),
            Self::Status => "by status".to_owned(),
            Self::Age => "by age".to_owned(),
            Self::Decor(id) => format!("by {id}"),
        }
    }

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

/// How names compare. One rule holds for the whole list, so the order stays total: numbers go by value (`naturalSort`) when every
/// workspace name is one `natural::compare` can judge (ASCII letters, digits, `-`, `_` and `.`), else every name orders by its
/// bytes, where TypeScript used the locale's collation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Names {
    Natural,
    Bytes,
}

impl Names {
    fn of(list: &[Entry]) -> Self {
        let judged = list
            .iter()
            .filter(|entry| entry.section != Section::Orchestration)
            .all(|entry| natural::judgeable(&entry.tab));

        if judged { Self::Natural } else { Self::Bytes }
    }

    fn compare(self, left: &str, right: &str) -> Ordering {
        match self {
            Self::Natural => natural::compare(left, right),
            Self::Bytes => left.cmp(right),
        }
    }
}

/// Where a card sorts by status: the agents that want you first, then busy, then the rest.
fn status_rank(entry: &Entry) -> u8 {
    if entry.failed() {
        0
    } else if wants_you(entry) {
        1
    } else if matches!(entry.state, Some(AgentState::Busy)) {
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

fn by_decor(id: &str, names: Names, left: &Entry, right: &Entry) -> Ordering {
    let value = |entry: &Entry| {
        entry
            .decor
            .as_ref()
            .and_then(|decor| decor.sort.get(id))
            .copied()
            .unwrap_or(f64::INFINITY)
    };

    value(left)
        .partial_cmp(&value(right))
        .unwrap_or(Ordering::Equal)
        .then_with(|| names.compare(&left.tab, &right.tab))
}

fn order_by(items: &mut [Entry], mode: &SidebarSort, names: Names) {
    match mode {
        SidebarSort::Alpha => items.sort_by(|left, right| names.compare(&left.tab, &right.tab)),
        SidebarSort::Status => items.sort_by(|left, right| {
            status_rank(left)
                .cmp(&status_rank(right))
                .then_with(|| names.compare(&left.tab, &right.tab))
        }),
        SidebarSort::Age => items.sort_by(|left, right| {
            by_since(left, right).then_with(|| names.compare(&left.tab, &right.tab))
        }),
        SidebarSort::Decor(id) => items.sort_by(|left, right| by_decor(id, names, left, right)),
    }
}

/// The orchestration tabs as they are, then the workspaces in their groups, each ordered by `mode`.
#[must_use]
pub fn sort_entries(list: &[Entry], mode: &SidebarSort) -> Vec<Entry> {
    let names = Names::of(list);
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

        order_by(&mut group, mode, names);
        sorted.extend(group);
    }

    sorted
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::entry::Decor;

    fn entry(tab: &str) -> Entry {
        Entry {
            tab: tab.to_owned(),
            section: Section::Workspaces,
            state: None,
            finish: None,
            fault: None,
            error: None,
            blocked: None,
            ..Entry::default()
        }
    }

    fn order(tabs: &[&str], mode: &SidebarSort) -> Vec<String> {
        let list: Vec<Entry> = tabs.iter().map(|tab| entry(tab)).collect();

        sort_entries(&list, mode)
            .into_iter()
            .map(|item| item.tab)
            .collect()
    }

    #[test]
    fn names_the_locale_cannot_judge_sort_by_bytes_for_the_whole_list() {
        // a10 < "a5 " < a9 by bytes: one rule for every name keeps the order total
        assert_eq!(
            order(&["a9", "a5 ", "a10"], &SidebarSort::Alpha),
            ["a10", "a5 ", "a9"]
        );
        assert_eq!(
            order(&["é", "b", "a b"], &SidebarSort::Alpha),
            ["a b", "b", "é"]
        );
    }

    #[test]
    fn judgeable_names_sort_by_value() {
        assert_eq!(
            order(&["a10", "a9", "a1"], &SidebarSort::Alpha),
            ["a1", "a9", "a10"]
        );
    }

    #[test]
    fn negative_zero_ties_with_zero_and_falls_to_the_name() {
        let with = |tab: &str, value: f64| {
            let mut item = entry(tab);
            item.decor = Some(Decor {
                sort: BTreeMap::from([("rank".to_owned(), value)]),
                group: BTreeMap::new(),
                badges: Vec::new(),
            });
            item
        };
        let list = vec![with("b", 0.0), with("a", -0.0)];
        let tabs: Vec<String> = sort_entries(&list, &SidebarSort::Decor("rank".to_owned()))
            .into_iter()
            .map(|item| item.tab)
            .collect();

        assert_eq!(tabs, ["a", "b"]);

        let list = vec![with("a", 0.0), with("b", -0.0)];
        let tabs: Vec<String> = sort_entries(&list, &SidebarSort::Decor("rank".to_owned()))
            .into_iter()
            .map(|item| item.tab)
            .collect();

        assert_eq!(tabs, ["a", "b"]);
    }
}
