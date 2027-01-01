//! The global search's results: what each one is, what it can do, and how they are grouped.

use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::Query;

const RECENT: &str = "Recent";

/// What a result is. Results group by it, in this order while nothing is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Action,
    Navigation,
    Workspace,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Action, Self::Navigation, Self::Workspace];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Action => "Actions",
            Self::Navigation => "Navigation",
            Self::Workspace => "Workspaces",
        }
    }

    /// Commands are listed before anything is typed; what is searched for is not, unless recent.
    const fn shown_before_typing(self) -> bool {
        match self {
            Self::Action | Self::Navigation => true,
            Self::Workspace => false,
        }
    }
}

/// What a result's row says, one variant for each shape of row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Line {
        /// Drawn before the label, such as a pull request number.
        lead: Option<String>,
        label: String,
    },
}

impl Content {
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Line { label, .. } => label,
        }
    }

    fn texts(&self) -> Vec<&str> {
        match self {
            Self::Line { lead, label } => lead
                .iter()
                .map(String::as_str)
                .chain([label.as_str()])
                .collect(),
        }
    }
}

/// An action beside the primary one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Secondary {
    /// What choosing it reports, unique among all results and their actions.
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    pub kind: Kind,
    pub content: Content,
    /// The key that does the same, for the shortcuts sheet's sake; no row shows it.
    pub key: Option<String>,
    /// Why it cannot run; it is listed all the same.
    pub reason: Option<String>,
    pub secondary: Vec<Secondary>,
}

impl Hit {
    #[must_use]
    pub fn new(id: impl Into<String>, kind: Kind, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            content: Content::Line {
                lead: None,
                label: label.into(),
            },
            key: None,
            reason: None,
            secondary: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_lead(self, lead: impl Into<String>) -> Self {
        let Content::Line { label, .. } = self.content;
        let lead = Some(lead.into());

        Self {
            content: Content::Line { lead, label },
            ..self
        }
    }

    /// The id of action `action`, where 0 is the primary one and has none of its own.
    #[must_use]
    pub fn secondary_id(&self, action: usize) -> Option<&str> {
        let at = action.checked_sub(1)?;

        self.secondary
            .get(at)
            .map(|secondary| secondary.id.as_str())
    }

    /// The action after `picked`, or before it, going round through the primary one.
    #[must_use]
    pub fn next_action(&self, picked: usize, back: bool) -> usize {
        let actions = self.secondary.len().saturating_add(1);
        let step = if back { actions.saturating_sub(1) } else { 1 };

        picked
            .saturating_add(step)
            .checked_rem(actions)
            .unwrap_or_default()
    }
}

/// A heading and the results under it, as indexes into what was searched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<usize>,
}

fn section(title: &'static str, rows: Vec<usize>) -> Option<Section> {
    (!rows.is_empty()).then_some(Section { title, rows })
}

/// What to list for `typed`. With nothing typed, the `recents` (ids, newest first) lead the
/// commands. Otherwise the best match comes first: results within their kind, then kinds by their best.
#[must_use]
pub fn sections<H: Borrow<Hit>, R: AsRef<str>>(
    hits: &[H],
    recents: &[R],
    typed: &str,
) -> Vec<Section> {
    let query = Query::new(typed);
    let of_kind = |kind: Kind| {
        hits.iter()
            .map(Borrow::borrow)
            .enumerate()
            .filter(move |(_, hit): &(usize, &Hit)| hit.kind == kind)
    };
    if query.is_empty() {
        let by_id: BTreeMap<&str, usize> = hits
            .iter()
            .enumerate()
            .map(|(at, hit)| (hit.borrow().id.as_str(), at))
            .collect();
        let recent: Vec<usize> = recents
            .iter()
            .filter_map(|id| by_id.get(id.as_ref()).copied())
            .collect();
        let listed: BTreeSet<usize> = recent.iter().copied().collect();
        let rest = Kind::ALL
            .into_iter()
            .filter(|kind| kind.shown_before_typing())
            .filter_map(|kind| {
                let rows = of_kind(kind).map(|(at, _)| at);
                let rows = rows.filter(|at| !listed.contains(at)).collect();

                section(kind.title(), rows)
            });

        return section(RECENT, recent).into_iter().chain(rest).collect();
    }
    let mut found: Vec<(u32, Section)> = Kind::ALL
        .into_iter()
        .filter_map(|kind| {
            let mut scored: Vec<(u32, usize)> = of_kind(kind)
                .filter_map(|(at, hit)| Some((query.score(&hit.content.texts())?, at)))
                .collect();
            scored.sort_by_key(|(score, _)| Reverse(*score));
            let best = scored.first()?.0;
            let rows = scored.into_iter().map(|(_, at)| at).collect();

            Some((best, section(kind.title(), rows)?))
        })
        .collect();
    found.sort_by_key(|(best, _)| Reverse(*best));

    found.into_iter().map(|(_, section)| section).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn hits() -> Vec<Hit> {
        vec![
            Hit::new("merge", Kind::Action, "Merge main"),
            Hit::new("mark", Kind::Action, "Mark every page"),
            Hit::new("fleet", Kind::Navigation, "Fleet"),
            Hit::new("ws:app-12", Kind::Workspace, "app-12"),
            Hit::new("ws:upgrade", Kind::Workspace, "Upgrade tokio").with_lead("#4087"),
        ]
    }

    type Listed = &'static [(&'static str, &'static [&'static str])];

    #[test]
    fn recents_and_commands_show_before_typing_and_a_query_finds_every_kind() {
        let cases: [(&[&str], &str, Listed); 6] = [
            (
                &[],
                "",
                &[("Actions", &["merge", "mark"]), ("Navigation", &["fleet"])],
            ),
            (
                &["ws:app-12", "gone", "mark"],
                " ",
                &[
                    ("Recent", &["ws:app-12", "mark"]),
                    ("Actions", &["merge"]),
                    ("Navigation", &["fleet"]),
                ],
            ),
            (&[], "4087", &[("Workspaces", &["ws:upgrade"])]),
            (&["mark"], "MER", &[("Actions", &["merge", "mark"])]),
            (&[], "app", &[("Workspaces", &["ws:app-12"])]),
            (&[], "zzzz", &[]),
        ];
        let hits = hits();

        for (recents, typed, expected) in cases {
            let listed: Vec<(&str, Vec<&str>)> = sections(&hits, recents, typed)
                .into_iter()
                .map(|section| {
                    let ids = section.rows.into_iter();
                    let ids = ids.filter_map(|at| hits.get(at).map(|hit| hit.id.as_str()));

                    (section.title, ids.collect())
                })
                .collect();
            let expected: Vec<(&str, Vec<&str>)> = expected
                .iter()
                .map(|(title, ids)| (*title, ids.to_vec()))
                .collect();

            assert_eq!(listed, expected, "{typed:?}");
        }
    }

    #[test]
    fn the_kind_with_the_closest_match_leads() {
        let hits = [
            Hit::new("mark", Kind::Action, "Mark every page"),
            Hit::new("ws", Kind::Workspace, "merge"),
        ];

        let titles: Vec<&str> = sections(&hits, &[""; 0], "merge")
            .into_iter()
            .map(|section| section.title)
            .collect();

        assert_eq!(titles, ["Workspaces", "Actions"]);
    }

    #[test]
    fn actions_cycle_through_the_primary_and_back() {
        let secondary = |id: &str| Secondary {
            id: id.to_owned(),
            label: id.to_owned(),
        };
        let hit = Hit {
            secondary: vec![secondary("web"), secondary("copy")],
            ..Hit::new("ws", Kind::Workspace, "ws")
        };
        let cases = [
            (0, false, 1, Some("web")),
            (1, false, 2, Some("copy")),
            (2, false, 0, None),
            (0, true, 2, Some("copy")),
        ];

        for (picked, back, next, id) in cases {
            let found = hit.next_action(picked, back);

            assert_eq!(
                (found, hit.secondary_id(found)),
                (next, id),
                "{picked} {back}"
            );
        }
    }
}
