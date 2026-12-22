//! The sidebar's hotkey help groups: its own keys, each pane's keys and the order they list in. The
//! tables mirror the shared key table and each pane's keyset; `tests/help_keys.rs` checks every pane against the frozen listing in `tests/golden/help_keys.json`.

use std::collections::BTreeMap;

use crate::help::{HelpEntry, HelpGroup};

/// The decorator group key, listed in the List group while a decorator gives groups.
const GROUP_KEY: (&str, &str) = ("b", "group by decorator / lanes");

fn entry(key: &str, word: &str) -> HelpEntry {
    HelpEntry {
        key: key.to_owned(),
        word: word.to_owned(),
    }
}

fn group(title: &str, entries: Pairs) -> HelpGroup {
    HelpGroup {
        title: title.to_owned(),
        entries: entries.iter().map(|(key, word)| entry(key, word)).collect(),
    }
}

/// Listed keys and what they do.
type Pairs = &'static [(&'static str, &'static str)];

const NAVIGATE: Pairs = &[
    ("j/k", "next / previous tab"),
    ("h/l", "tab history back / forward"),
    ("1-9", "go to workspace"),
    ("click", "go to tab"),
    ("a", "next tab needing you"),
    ("p", "Stats tab"),
];
const WORKSPACE: Pairs = &[
    ("n", "new workspace"),
    ("z", "freeze (icebox)"),
    ("R", "review proposals"),
    ("d d", "kill, twice to confirm"),
    ("␣", "expand this card"),
];
const LIST: Pairs = &[
    ("s", "sort order"),
    ("f", "focus: needs-you only"),
    ("c", "fold / open this group"),
    ("v", "compact / wide cards"),
];
const OTHER: Pairs = &[
    ("A", "artifacts viewer"),
    ("?", "this help"),
    ("q", "quit sidebar"),
];
const TICKETS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("</>", "column"),
    ("⏎", "go"),
    ("l", "open"),
    ("n", "new"),
    ("o", "open in browser"),
    ("/", "filter"),
    ("s", "sort"),
    ("S", "asc/desc"),
    ("x", "silence"),
    ("v", "view"),
    ("r", "refresh"),
    ("q", "quit"),
];
const PULL_REQUESTS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("⏎", "go"),
    ("␣", "more"),
    ("tab", "table"),
    ("o", "open in browser"),
    ("x", "silence"),
    ("r", "refresh"),
    ("q", "quit"),
    ("m", "merge"),
    ("y", "ready"),
    ("u", "update branch"),
    ("R", "rerun failed"),
    ("A", "stop auto-merge"),
    ("w", "pause / resume watch"),
    ("W", "wake workspace"),
];
const REQUESTS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("A", "approve once"),
    ("d", "deny"),
    ("q", "quit"),
    ("w", "approve for workspace"),
];
const LOCAL_REVIEW: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("⏎", "review chunk by chunk"),
    ("z", "thaw"),
    ("d", "drop from this list"),
    ("r", "refresh"),
    ("q", "quit"),
];
const STATS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("</>", "column"),
    ("/", "filter"),
    ("v", "view"),
    ("f", "from"),
    ("s", "sort"),
    ("S", "asc/desc"),
    ("r", "refresh"),
    ("q", "quit"),
    ("t", "filter threshold (commands) / tree (procs)"),
    ("w", "window"),
    ("b", "group by"),
];
const EXPLORE: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("⏎", "open"),
    ("q", "quit"),
];
const REVIEWS_TABLE: Pairs = &[
    ("v", "view"),
    ("P", "post"),
    ("A", "approve"),
    ("X", "dismiss"),
    ("s", "sort"),
];
const CHECKS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("</>", "column"),
    ("d", "stop check"),
    ("v", "view"),
    ("S", "asc/desc"),
    ("r", "refresh"),
    ("q", "quit"),
    ("K/J", "move ticket up / down"),
];
const CALLS: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("</>", "column"),
    ("/", "filter"),
    ("v", "view"),
    ("S", "asc/desc"),
    ("r", "refresh"),
    ("q", "quit"),
    ("t", "threshold of the slow / large filter"),
    ("w", "window"),
];
const FROZEN: Pairs = &[
    ("j/k", "move"),
    ("g/G", "ends"),
    ("z", "thaw"),
    ("v", "tickets"),
    ("r", "refresh"),
    ("q", "quit"),
];

/// The sidebar's own keys, grouped by what they act on.
const SIDEBAR: [(&str, Pairs); 4] = [
    ("Navigate", NAVIGATE),
    ("Workspace", WORKSPACE),
    ("List", LIST),
    ("Other", OTHER),
];

/// A pane's keys: the orchestration tab's pane that shows them, the group's title and its keys.
type PaneTable = (&'static str, &'static str, Pairs);

/// Every pane's keys in the order the tabs run, then the sub-views that live inside them.
const PANES: [PaneTable; 10] = [
    ("worklist", "Tickets", TICKETS),
    ("prs", "Pull Requests", PULL_REQUESTS),
    ("requests", "Requests", REQUESTS),
    ("local-review-pane", "Local review", LOCAL_REVIEW),
    ("perf", "Stats", STATS),
    ("explore", "Explore", EXPLORE),
    ("prs", "Pull Requests · reviews table", REVIEWS_TABLE),
    ("perf", "Stats · checks", CHECKS),
    ("perf", "Stats · calls and check runs", CALLS),
    ("worklist", "Tickets · frozen", FROZEN),
];

/// Panes whose first group is a main group (the rest are sub-views).
const MAIN_PANES: usize = 6;
/// The panes the orchestration layout opens a tab for.
const KNOWN_PANES: [&str; 6] = [
    "worklist",
    "prs",
    "requests",
    "local-review-pane",
    "perf",
    "explore",
];

/// What the root config's `bindings` add: entries after a pane's main group (by pane), and the sidebar's own group.
#[derive(Debug, Default, Clone)]
pub struct BoundKeys {
    pub panes: BTreeMap<String, Vec<HelpEntry>>,
    pub sidebar: Vec<HelpEntry>,
}

/// How the sidebar lists its keys.
#[derive(Debug, Default, Clone, Copy)]
pub struct HelpOptions<'a> {
    /// A decorator gives groups, so the group key does something.
    pub group_key: bool,
    /// Why a `bindings` block would not load; it heads the bindings group.
    pub fault: Option<&'a str>,
}

fn sidebar_groups(group_key: bool) -> Vec<HelpGroup> {
    SIDEBAR
        .iter()
        .map(|(title, entries)| {
            let mut made = group(title, entries);

            if group_key && *title == "List" {
                made.entries.push(entry(GROUP_KEY.0, GROUP_KEY.1));
            }

            made
        })
        .collect()
}

/// The groups to list for the tab whose pane is `pane`: that pane's own first (with its sub-views), then the sidebar's keys,
/// then the other panes; a workspace tab has no pane, so the sidebar's keys lead.
#[must_use]
pub fn help_groups(
    pane: Option<&str>,
    bound: &BoundKeys,
    options: HelpOptions<'_>,
) -> Vec<HelpGroup> {
    let main_group = |name: &str| ["worklist", "prs"].contains(&name);
    let (mine, rest): (Vec<_>, Vec<_>) = PANES
        .iter()
        .enumerate()
        .filter(|(_, (name, _, _))| KNOWN_PANES.contains(name))
        .map(|(position, (name, title, entries))| {
            let mut made = group(title, entries);

            if position < MAIN_PANES && main_group(name) {
                made.entries
                    .extend(bound.panes.get(*name).into_iter().flatten().cloned());
            }

            (*name, made)
        })
        .partition(|(name, _)| Some(*name) == pane);
    let mut sidebar = sidebar_groups(options.group_key);
    let extra: Vec<HelpEntry> = options
        .fault
        .map(|fault| entry("!", fault))
        .into_iter()
        .chain(bound.sidebar.iter().cloned())
        .collect();

    if !extra.is_empty() {
        sidebar.push(HelpGroup {
            title: "Bindings".to_owned(),
            entries: extra,
        });
    }

    mine.into_iter()
        .map(|(_, made)| made)
        .chain(sidebar)
        .chain(rest.into_iter().map(|(_, made)| made))
        .collect()
}
