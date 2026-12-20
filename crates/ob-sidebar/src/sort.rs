//! The order of the list (`sortEntries` of `src/sidebar.ts`, `sortBy` of `src/sort-mode.ts`).

use std::cmp::Ordering;

use ob_cli::natural;
use ob_decor::clean_text;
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

/// A group view: the decorator whose groups head the Workspaces frame, and the order its config lists them in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grouping {
    pub id: String,
    pub listed: Vec<String>,
}

/// The longest a group name is, as a printed group is cut.
const MAX_GROUP_COLS: usize = 24;

/// The heading of a workspace no decorator put in a group.
const NO_GROUP: &str = "other";

fn config_group(name: &str) -> Option<String> {
    let cleaned = clean_text(name, MAX_GROUP_COLS);

    (!cleaned.is_empty() && cleaned != NO_GROUP).then_some(cleaned)
}

/// The headings of a group view, top to bottom: `configured` in order, then the others `present`, by name, then the heading of those with none.
#[must_use]
pub fn group_order(configured: &[String], present: &[String]) -> Vec<String> {
    let mut first: Vec<String> = Vec::new();

    for name in configured.iter().filter_map(|name| config_group(name)) {
        if !first.contains(&name) {
            first.push(name);
        }
    }

    let mut rest: Vec<String> = Vec::new();

    for name in present {
        if !first.contains(name) && name != NO_GROUP && !rest.contains(name) {
            rest.push(name.clone());
        }
    }

    let order = if rest.iter().all(|name| natural::judgeable(name)) {
        Names::Natural
    } else {
        Names::Bytes
    };

    rest.sort_by(|left, right| order.compare(left, right));
    first.extend(rest);
    first.push(NO_GROUP.to_owned());

    first
}

fn grouped(list: &[Entry], mode: &SidebarSort, names: Names, grouping: &Grouping) -> Vec<Entry> {
    let workspaces: Vec<Entry> = list
        .iter()
        .filter(|entry| entry.section != Section::Orchestration)
        .map(|entry| {
            let group = entry
                .decor
                .as_ref()
                .and_then(|decor| decor.group.get(&grouping.id))
                .cloned()
                .unwrap_or_else(|| NO_GROUP.to_owned());

            Entry {
                group: Some(group),
                ..entry.clone()
            }
        })
        .collect();
    let headed: Vec<String> = workspaces
        .iter()
        .filter_map(|entry| entry.group.clone())
        .collect();
    let mut sorted: Vec<Entry> = Vec::new();

    for heading in group_order(&grouping.listed, &headed) {
        let mut group: Vec<Entry> = workspaces
            .iter()
            .filter(|entry| entry.group.as_deref() == Some(heading.as_str()))
            .cloned()
            .collect();

        order_by(&mut group, mode, names);
        sorted.extend(group);
    }

    sorted
}

/// The orchestration tabs as they are, then the workspaces ordered by `mode`: in their lanes, or, with `grouping`, under that
/// decorator's groups.
#[must_use]
pub fn sort_entries(list: &[Entry], mode: &SidebarSort, grouping: Option<&Grouping>) -> Vec<Entry> {
    let names = Names::of(list);
    let mut sorted: Vec<Entry> = list
        .iter()
        .filter(|entry| entry.section == Section::Orchestration)
        .cloned()
        .collect();

    if let Some(view) = grouping {
        sorted.extend(grouped(list, mode, names, view));

        return sorted;
    }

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

        sort_entries(&list, mode, None)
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
        let tabs: Vec<String> = sort_entries(&list, &SidebarSort::Decor("rank".to_owned()), None)
            .into_iter()
            .map(|item| item.tab)
            .collect();

        assert_eq!(tabs, ["a", "b"]);

        let list = vec![with("a", 0.0), with("b", -0.0)];
        let tabs: Vec<String> = sort_entries(&list, &SidebarSort::Decor("rank".to_owned()), None)
            .into_iter()
            .map(|item| item.tab)
            .collect();

        assert_eq!(tabs, ["a", "b"]);
    }
}
