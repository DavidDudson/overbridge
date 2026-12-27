//! The headings the work list folds its tickets under.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ob_proto::gui::{EpicProgress, WorkRow, Worklist};

use crate::worklist::{Row, epic_text};

/// What the list's headings are of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grouping {
    #[default]
    Repo,
    /// No headings: one list in the sort's order.
    Flat,
    Epic,
}

impl Grouping {
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Repo => Self::Flat,
            Self::Flat => Self::Epic,
            Self::Epic => Self::Repo,
        }
    }

    /// The group a ticket is in, empty when it has none; no key without headings.
    pub(crate) fn key(self, work: &WorkRow) -> Option<Cow<'_, str>> {
        match self {
            Self::Repo => Some(repo_key(work)),
            Self::Flat => None,
            Self::Epic => Some(Cow::Borrowed(epic_key(work))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupHead {
    pub key: String,
    pub title: String,
    pub summary: String,
    pub open: bool,
    pub before: usize,
}

pub(crate) fn epic_key(work: &WorkRow) -> &str {
    work.epic
        .as_deref()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| epic_text(work))
}

/// A ticket of several repos is listed once, under all of them.
fn repo_key(work: &WorkRow) -> Cow<'_, str> {
    match work.repos.as_deref() {
        None => Cow::Borrowed(&work.repo),
        Some([only]) => Cow::Borrowed(only),
        Some(repos) => {
            let names: BTreeSet<&str> = repos.iter().map(String::as_str).collect();

            Cow::Owned(names.into_iter().collect::<Vec<_>>().join(", "))
        }
    }
}

fn need(count: usize) -> String {
    if count == 1 {
        "1 needs you".to_owned()
    } else {
        format!("{count} need you")
    }
}

fn epic_summary(progress: Option<EpicProgress>, waiting: usize) -> String {
    match progress {
        Some(EpicProgress { done, total }) => format!("{done} of {total} done, {}", need(waiting)),
        None => need(waiting),
    }
}

fn repo_summary(tickets: usize, waiting: usize) -> String {
    let noun = if tickets == 1 { "ticket" } else { "tickets" };

    format!("{tickets} {noun}, {}", need(waiting))
}

/// Groups come in the order of their first row, the one with no key last.
pub(crate) fn grouped<'model>(
    list: &Worklist,
    rows: Vec<Row<'model>>,
    grouping: Grouping,
    folded: &BTreeSet<(Grouping, String)>,
    needs_you: &BTreeSet<String>,
) -> (Vec<Row<'model>>, Vec<GroupHead>) {
    if grouping == Grouping::Flat {
        return (rows, Vec::new());
    }
    let mut groups: Vec<(Cow<'_, str>, Vec<Row<'model>>)> = Vec::new();
    for row in rows {
        let key = grouping.key(row.work).unwrap_or_default();
        match groups.iter_mut().find(|(found, _)| *found == key) {
            Some((_, members)) => members.push(row),
            None => groups.push((key, vec![row])),
        }
    }
    groups.sort_by_key(|(key, _)| key.is_empty());

    let mut shown = Vec::new();
    let mut heads = Vec::new();
    for (key, members) in groups {
        let all = || {
            list.rows
                .iter()
                .filter(|work| grouping.key(work).as_deref() == Some(&*key))
        };
        let needs = |work: &WorkRow| needs_you.contains(&work.url) || needs_you.contains(&work.id);
        let (title, summary) = match grouping {
            Grouping::Epic => (
                all()
                    .map(epic_text)
                    .find(|text| !text.is_empty())
                    .unwrap_or("No epic")
                    .to_owned(),
                epic_summary(
                    all().find_map(|work| work.epic_progress),
                    all().filter(|work| needs(work)).count(),
                ),
            ),
            Grouping::Repo | Grouping::Flat => (
                if key.is_empty() {
                    "No repo".to_owned()
                } else {
                    key.to_string()
                },
                repo_summary(
                    members.len(),
                    members.iter().filter(|row| needs(row.work)).count(),
                ),
            ),
        };
        let open = !folded.contains(&(grouping, key.to_string()));
        heads.push(GroupHead {
            key: key.into_owned(),
            title,
            summary,
            open,
            before: shown.len(),
        });
        if open {
            shown.extend(members);
        }
    }

    (shown, heads)
}
