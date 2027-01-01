//! The levels and matches panel: which GitHub issues and PRs were joined into a ticket, and the guessed blockers
//! still waiting for an answer.

use std::collections::HashMap;

use ob_proto::gui::{LevelMapping, WorkLinkKind, Worklist};
use ob_worklist::key_of;

use crate::level_fields::{LEVEL_FIELDS, LevelField};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedLine {
    pub key: String,
    pub title: String,
    /// What is the same ticket, such as `issue app#5`.
    pub links: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuessLine {
    pub blocked: String,
    pub blocker: String,
    /// The words of the blocked item's description.
    pub quote: String,
    pub blocked_url: String,
    /// Empty when the blocker is not in the list.
    pub blocker_url: String,
}

impl GuessLine {
    /// Whether one tracker holds both: two Jira tickets, or two GitHub issues.
    #[must_use]
    pub fn linkable(&self) -> bool {
        let sides = [
            (&self.blocked, &self.blocked_url),
            (&self.blocker, &self.blocker_url),
        ];
        let tickets = sides.iter().all(|(key, _)| !key.contains('#'));
        let issues = sides
            .iter()
            .all(|(key, url)| key.contains('#') && url.contains("/issues/"));

        tickets || issues
    }
}

/// How one level or field of the graph is read from each tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelLine {
    pub graph: &'static str,
    pub jira: &'static str,
    pub github: &'static str,
}

const fn level(graph: &'static str, jira: &'static str, github: &'static str) -> LevelLine {
    LevelLine {
        graph,
        jira,
        github,
    }
}

/// What the work list's reads do, in words: keep it in step with `ob-refresh`'s `worklist_board`, `ob-provider-jira-run`'s `work_rows` and
/// `worklist_join`.
pub const LEVELS: [LevelLine; 7] = [
    level("Initiative", "Initiative, or a type above Epic", "Project"),
    level(
        "Epic",
        "Epic",
        "Issue of type Epic, or one whose sub-issues have their own",
    ),
    level("Task", "Story, task or bug", "Issue"),
    level("Subtask", "Sub-task", "Sub-issue of a task"),
    level("Blocked by", "\"Blocks\" links", "\"Blocked by\" links"),
    level(
        "Priority",
        "Priority",
        "Priority field in the project, or a P0 to P3 label",
    ),
    level(
        "Same ticket",
        "Linked GitHub issue or PR",
        "A Jira key in the branch, title or description",
    ),
];

/// One row of the level table under the mapping in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelText {
    pub graph: &'static str,
    pub jira: String,
    pub github: String,
}

/// [`LEVELS`] with the listed names ahead of the built-in rules they add to.
fn level_texts(mapping: &LevelMapping) -> Vec<LevelText> {
    let cell = |field: Option<&LevelField>, built_in: &str| {
        let listed = field.map_or_else(String::new, |field| field.text(mapping));
        if listed.is_empty() {
            built_in.to_owned()
        } else {
            format!("{listed}, or {built_in}")
        }
    };
    let (named, priorities) = LEVEL_FIELDS.split_at(8);
    let labels = priorities
        .iter()
        .zip(["P0", "P1", "P2", "P3"])
        .map(|(field, rank)| (rank, field.text(mapping)))
        .filter(|(_, listed)| !listed.is_empty())
        .fold(String::new(), |labels, (rank, listed)| {
            labels + "; " + rank + ": " + &listed
        });
    let mut pairs = named.chunks(2);

    LEVELS
        .iter()
        .map(|level| {
            let pair = pairs.next().unwrap_or_default();
            let github = cell(pair.get(1), level.github);

            LevelText {
                graph: level.graph,
                jira: cell(pair.first(), level.jira),
                github: if level.graph == "Priority" {
                    github + &labels
                } else {
                    github
                },
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
    pub levels: Vec<LevelText>,
    pub joined: Vec<JoinedLine>,
    pub guesses: Vec<GuessLine>,
}

/// Every match of the list, whatever the filter shows.
pub(crate) fn matches(list: &Worklist) -> Matches {
    let joined = list
        .rows
        .iter()
        .filter(|work| !work.links.is_empty())
        .map(|work| JoinedLine {
            key: key_of(work),
            title: work.title.clone(),
            links: work
                .links
                .iter()
                .map(|link| {
                    let kind = match link.kind {
                        WorkLinkKind::Pr => "PR",
                        WorkLinkKind::Issue | WorkLinkKind::Unknown => "issue",
                    };

                    format!("{kind} {}", link.id)
                })
                .collect(),
        })
        .collect();
    let pages: HashMap<String, &str> = list
        .rows
        .iter()
        .map(|work| (key_of(work), work.url.as_str()))
        .collect();
    let guesses = list
        .rows
        .iter()
        .flat_map(|work| {
            work.guesses.iter().map(|guess| GuessLine {
                blocked_url: work.url.clone(),
                blocker_url: pages.get(&guess.id).copied().unwrap_or("").to_owned(),
                blocked: key_of(work),
                blocker: guess.id.clone(),
                quote: guess.quote.clone(),
            })
        })
        .collect();

    Matches {
        levels: level_texts(&list.levels),
        joined,
        guesses,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::tickets("ENG-1", "j/browse/ENG-1", "OPS-2", "", true)]
    #[case::issues("app#1", "g/o/app/issues/1", "lib#2", "g/o/lib/issues/2", true)]
    #[case::across("ENG-1", "j/browse/ENG-1", "app#2", "g/o/app/issues/2", false)]
    #[case::pull("app#1", "g/o/app/issues/1", "app#3", "g/o/app/pull/3", false)]
    fn only_a_pair_one_tracker_holds_is_linkable(
        #[case] blocked: &str,
        #[case] blocked_url: &str,
        #[case] blocker: &str,
        #[case] blocker_url: &str,
        #[case] want: bool,
    ) {
        let guess = GuessLine {
            blocked: blocked.to_owned(),
            blocker: blocker.to_owned(),
            quote: String::new(),
            blocked_url: blocked_url.to_owned(),
            blocker_url: blocker_url.to_owned(),
        };

        assert_eq!(guess.linkable(), want);
    }

    #[test]
    fn listed_names_lead_the_rule_they_add_to() {
        let mapping: LevelMapping = serde_json::from_value(json!({
            "jira": {"epic": ["Feature"]},
            "priority": {"p1": ["urgent", "hot"]},
        }))
        .expect("a mapping");

        let rows = level_texts(&mapping);

        assert_eq!(rows[1].jira, "Feature, or Epic");
        assert_eq!(rows[2].jira, "Story, task or bug");
        assert_eq!(
            rows[5].github,
            "Priority field in the project, or a P0 to P3 label; P1: urgent, hot"
        );
    }

    #[test]
    fn joined_tickets_and_open_guesses_are_listed() {
        let list: Worklist = serde_json::from_value(json!({"at": 1, "notes": [], "rows": [{
            "repo": "ENG", "id": "ENG-1", "title": "Audit", "url": "u", "status": "todo",
            "labels": [], "blockedBy": [], "updatedAt": "2026-01-01T00:00:00Z",
            "links": [{"kind": "issue", "id": "app#5", "url": "u/5"}],
            "guesses": [{"id": "ENG-2", "quote": "after ENG-2"}],
        }]}))
        .expect("a worklist");

        let found = matches(&list);

        assert_eq!(
            Matches {
                levels: Vec::new(),
                ..found
            },
            Matches {
                levels: Vec::new(),
                joined: vec![JoinedLine {
                    key: "ENG-1".to_owned(),
                    title: "Audit".to_owned(),
                    links: vec!["issue app#5".to_owned()],
                }],
                guesses: vec![GuessLine {
                    blocked: "ENG-1".to_owned(),
                    blocker: "ENG-2".to_owned(),
                    quote: "after ENG-2".to_owned(),
                    blocked_url: "u".to_owned(),
                    blocker_url: String::new(),
                }],
            }
        );
    }
}
