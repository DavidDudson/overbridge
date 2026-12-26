//! The levels and matches panel: which GitHub issues and PRs were joined into a ticket, and the guessed blockers
//! still waiting for an answer.

use std::collections::HashMap;

use ob_proto::gui::{WorkLinkKind, Worklist};
use ob_worklist::key_of;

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

/// What the work list's reads do, in words: keep it in step with `ob-cli`'s `worklist_board`, `worklist_jira` and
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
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

    Matches { joined, guesses }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn joined_tickets_and_open_guesses_are_listed() {
        let list: Worklist = serde_json::from_value(json!({"at": 1, "notes": [], "rows": [{
            "repo": "ENG", "id": "ENG-1", "title": "Audit", "url": "u", "status": "todo",
            "labels": [], "blockedBy": [], "updatedAt": "2026-01-01T00:00:00Z",
            "links": [{"kind": "issue", "id": "app#5", "url": "u/5"}],
            "guesses": [{"id": "ENG-2", "quote": "after ENG-2"}],
        }]}))
        .expect("a worklist");

        assert_eq!(
            matches(&list),
            Matches {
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
