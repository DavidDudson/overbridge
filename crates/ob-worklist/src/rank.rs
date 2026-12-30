use ob_fs::armada_priority::{armada_part, unclassed_part};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use ob_ids::is_jira_key;
use ob_proto::gui::{Frees, WorkLinkKind, WorkRow, WorkStatus};
use serde::Deserialize;

/// Rank 0 is first in the repo's `priority-classes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub rank: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranked {
    /// The armada the row sorts in; 0 while no armada holds anything.
    pub armada: usize,
    pub row: WorkRow,
    pub key: String,
    pub rank: usize,
    pub ready: bool,
    pub stream: usize,
    pub reasons: Vec<String>,
    /// The row's field, else its labels (0 most urgent, 9 none).
    pub prio: u8,
    pub class_rank: Option<usize>,
}

/// Sorts after every labelled priority.
const NO_PRIORITY: u8 = 9;

/// The repos a row can be started in: its `repos`, else its own repo.
#[must_use]
pub fn row_repos(row: &WorkRow) -> Vec<&str> {
    row.repos.as_ref().map_or_else(
        || vec![row.repo.as_str()],
        |repos| repos.iter().map(String::as_str).collect(),
    )
}

/// A Jira key is unique on its own; a bare number needs its repo.
#[must_use]
pub fn key_of(row: &WorkRow) -> String {
    if is_jira_key(&row.id) {
        row.id.clone()
    } else {
        format!("{}#{}", row.repo, row.id)
    }
}

/// Rows sharing a key can still differ in repos, labels or type, hence class.
pub type ClassKey = (String, Vec<String>, Vec<String>, Option<String>);

#[must_use]
pub fn class_key(row: &WorkRow) -> ClassKey {
    (
        key_of(row),
        row_repos(row).into_iter().map(str::to_owned).collect(),
        row.labels.clone(),
        row.kind.clone(),
    )
}

/// As JavaScript: by UTF-16 code unit.
fn utf16_cmp(first: &str, second: &str) -> Ordering {
    first.encode_utf16().cmp(second.encode_utf16())
}

fn named_priority(name: &str) -> Option<u8> {
    match name {
        "critical" => Some(0),
        "high" => Some(1),
        "medium" => Some(2),
        "low" => Some(3),
        _ => None,
    }
}

fn label_priority(label: &str) -> Option<u8> {
    let lower = label.to_lowercase();

    match lower.as_str() {
        "p0" => Some(0),
        "p1" => Some(1),
        "p2" => Some(2),
        "p3" => Some(3),
        _ => named_priority(
            lower
                .strip_prefix("priority")?
                .trim_start_matches([':', '/', ' ', '-']),
        ),
    }
}

/// From `p0`..`p3` or `priority: high|medium|low`: the most urgent label's, else none.
fn priority_of(labels: &[String]) -> u8 {
    labels
        .iter()
        .filter_map(|label| label_priority(label))
        .min()
        .unwrap_or(NO_PRIORITY)
}

#[must_use]
pub fn row_priority(row: &WorkRow) -> u8 {
    row.priority.unwrap_or_else(|| priority_of(&row.labels))
}

fn find(parent: &mut HashMap<String, String>, key: &str) -> String {
    let mut root = key.to_owned();

    while let Some(next) = parent.get(&root) {
        if *next == root {
            break;
        }
        root.clone_from(next);
    }

    parent.insert(key.to_owned(), root.clone());

    root
}

fn union(parent: &mut HashMap<String, String>, first: &str, second: &str) {
    if !parent.contains_key(first) || !parent.contains_key(second) {
        return;
    }

    let (root_first, root_second) = (find(parent, first), find(parent, second));
    let (low, high) = if utf16_cmp(&root_first, &root_second) == Ordering::Greater {
        (root_second, root_first)
    } else {
        (root_first, root_second)
    };

    parent.insert(high, low);
}

/// Components over blocker and parent edges, numbered from 1 by smallest member key.
fn streams(rows: &[WorkRow]) -> HashMap<String, usize> {
    let mut keys: Vec<String> = rows.iter().map(key_of).collect();
    keys.sort_by(|first, second| utf16_cmp(first, second));
    let mut parent: HashMap<String, String> =
        keys.iter().map(|key| (key.clone(), key.clone())).collect();

    for row in rows {
        let own = key_of(row);

        for blocker in &row.blocked_by {
            union(&mut parent, &own, blocker);
        }

        if let Some(above) = &row.parent {
            union(&mut parent, &own, above);
        }
    }

    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut out = HashMap::new();

    for key in keys {
        let root = find(&mut parent, &key);
        let next = numbers.len().saturating_add(1);
        let number = *numbers.entry(root).or_insert(next);
        out.insert(key, number);
    }

    out
}

struct Scored {
    row: WorkRow,
    key: String,
    ready: bool,
    prio: u8,
    armada: usize,
    class_rank: usize,
    behind: u32,
    unblocks: usize,
    parent_busy: bool,
    reasons: Vec<String>,
}

fn is_done(by_key: &HashMap<String, &WorkRow>, key: &str) -> bool {
    by_key
        .get(key)
        .is_some_and(|other| matches!(other.status, WorkStatus::Done))
}

fn reasons_of(scored: &Scored, row: &WorkRow, class: Option<&Class>) -> Vec<String> {
    let first = if scored.ready {
        "ready"
    } else if matches!(row.status, WorkStatus::InProgress) {
        "in progress"
    } else {
        "waiting on blockers"
    };
    let mut reasons = vec![first.to_owned()];

    if scored.prio < NO_PRIORITY {
        reasons.push(format!("priority p{}", scored.prio));
    }

    if let Some(class) = class {
        reasons.push(format!("class {}", class.name));
    }

    if scored.unblocks > 0 {
        reasons.push(format!("unblocks {}", scored.unblocks));
    }

    if scored.parent_busy {
        reasons.push("parent in progress".to_owned());
    }

    reasons
}

fn order(first: &Scored, second: &Scored) -> Ordering {
    second
        .ready
        .cmp(&first.ready)
        .then(first.armada.cmp(&second.armada))
        .then(first.prio.cmp(&second.prio))
        .then(first.class_rank.cmp(&second.class_rank))
        .then(first.behind.cmp(&second.behind))
        .then(second.unblocks.cmp(&first.unblocks))
        .then(second.parent_busy.cmp(&first.parent_busy))
        .then_with(|| utf16_cmp(&first.row.updated_at, &second.row.updated_at))
        .then_with(|| utf16_cmp(&first.key, &second.key))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Wait {
    pub blocker: String,
    pub blocked: String,
}

/// What waits on each open row that blocks another, by its key. Counts direct and indirect waiters. A done row neither
/// waits nor passes waiting on; a blocker cycle counts each row once, never itself.
#[must_use]
pub fn frees(rows: &[WorkRow], outside: &[Wait]) -> HashMap<String, Frees> {
    let mut waiting: HashMap<String, Vec<String>> = HashMap::new();
    let by_url: HashMap<&str, &WorkRow> = rows
        .iter()
        .flat_map(|row| {
            row.links
                .iter()
                .filter(|link| link.kind == WorkLinkKind::Issue)
                .map(|link| link.url.as_str())
                .chain([row.url.as_str()])
                .map(move |url| (url, row))
        })
        .filter(|(url, _)| !url.is_empty())
        .collect();
    let named = |url: &str| {
        by_url
            .get(url)
            .map_or_else(|| url.to_owned(), |row| key_of(row))
    };

    for row in rows
        .iter()
        .filter(|row| !matches!(row.status, WorkStatus::Done))
    {
        for blocker in &row.blocked_by {
            waiting
                .entry(blocker.clone())
                .or_default()
                .push(key_of(row));
        }
    }

    for wait in outside.iter().filter(|wait| {
        by_url
            .get(wait.blocked.as_str())
            .is_none_or(|row| !matches!(row.status, WorkStatus::Done))
    }) {
        waiting
            .entry(named(&wait.blocker))
            .or_default()
            .push(named(&wait.blocked));
    }

    rows.iter()
        .filter(|row| !matches!(row.status, WorkStatus::Done))
        .filter_map(|row| {
            let key = key_of(row);
            let below = |of: &str| waiting.get(of).into_iter().flatten().map(String::as_str);
            let mut direct: HashSet<&str> = below(&key).collect();

            direct.remove(key.as_str());
            let mut seen = direct.clone();
            let mut queue: Vec<&str> = direct.iter().copied().collect();

            while let Some(next) = queue.pop() {
                queue.extend(below(next).filter(|found| *found != key && seen.insert(found)));
            }

            (!seen.is_empty()).then(|| {
                let counts = Frees {
                    direct: direct.len(),
                    total: seen.len(),
                };

                (key, counts)
            })
        })
        .collect()
}

/// The open rows in pick-up order.
///
/// The first differing rule decides: ready, priority field else label, class from
/// `class_of`, work closer to shipping (`behind_of`, lower first), more open items unblocked, parent in progress, least recently updated, `repo#id`.
#[must_use]
pub fn rank(
    rows: &[WorkRow],
    class_of: &dyn Fn(&WorkRow) -> Option<Class>,
    behind_of: &dyn Fn(&WorkRow) -> u32,
) -> Vec<Ranked> {
    let by_key: HashMap<String, &WorkRow> = rows.iter().map(|row| (key_of(row), row)).collect();
    let stream = streams(rows);
    let open: Vec<&WorkRow> = rows
        .iter()
        .filter(|row| !matches!(row.status, WorkStatus::Done))
        .collect();
    let mut fan_out: HashMap<&str, usize> = HashMap::new();

    for blocker in open.iter().flat_map(|row| &row.blocked_by) {
        let slot = fan_out.entry(blocker.as_str()).or_default();
        *slot = slot.saturating_add(1);
    }

    let mut scored: Vec<(Scored, Option<Class>)> = open
        .iter()
        .map(|row| {
            let key = key_of(row);
            let class = class_of(row);
            let item = Scored {
                row: (*row).clone(),
                ready: matches!(row.status, WorkStatus::Todo)
                    && row
                        .blocked_by
                        .iter()
                        .all(|blocker| is_done(&by_key, blocker)),
                prio: row_priority(row),
                armada: armada_part(class.as_ref().map(|found| found.rank)),
                class_rank: class.as_ref().map_or(usize::MAX, |found| found.rank),
                behind: behind_of(row),
                unblocks: fan_out.get(key.as_str()).copied().unwrap_or(0),
                parent_busy: row
                    .parent
                    .as_ref()
                    .and_then(|above| by_key.get(above))
                    .is_some_and(|above| matches!(above.status, WorkStatus::InProgress)),
                reasons: Vec::new(),
                key,
            };

            (item, class)
        })
        .collect();

    for (item, class) in &mut scored {
        item.reasons = reasons_of(item, &item.row, class.as_ref());
    }

    let unclassed = unclassed_part(
        scored
            .iter()
            .map(|(_, class)| class.as_ref().map(|found| found.rank)),
    );
    for (item, class) in &mut scored {
        if class.is_none() {
            item.armada = unclassed;
        }
    }
    scored.sort_by(|(first, _), (second, _)| order(first, second));

    scored
        .into_iter()
        .enumerate()
        .map(|(index, (item, _))| Ranked {
            rank: index.saturating_add(1),
            armada: item.armada,
            stream: stream.get(&item.key).copied().unwrap_or(0),
            class_rank: (item.class_rank != usize::MAX).then_some(item.class_rank),
            row: item.row,
            key: item.key,
            ready: item.ready,
            reasons: item.reasons,
            prio: item.prio,
        })
        .collect()
}
