//! The levels and matches panel: which GitHub issues and PRs were joined into a ticket, and the guessed blockers
//! still waiting for an answer.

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
}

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
    let guesses = list
        .rows
        .iter()
        .flat_map(|work| {
            work.guesses.iter().map(|guess| GuessLine {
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
                }],
            }
        );
    }
}
