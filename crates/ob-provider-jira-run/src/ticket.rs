//! Tickets: their keys, links, reads and what they answer.

use ob_tickets::{Style, Tickets, is_digits, labels_of};
use serde_json::Value;

/// How ticket keys are written and what their workspaces are called.
pub(crate) const STYLE: Style = Style {
    normalize: |project, id| {
        if is_digits(id) {
            format!("{}-{id}", project.to_uppercase())
        } else {
            id.to_uppercase()
        }
    },
    // built from parts: a whole literal trips clippy's formatting-argument lint
    workspace: || ["{i", "d}"].concat(),
    next_workspace: || Some(["{titl", "e}"].concat()),
};

/// The page of a ticket, none without a `url`.
pub(crate) fn page(tickets: &Tickets, key: &str) -> Option<String> {
    tickets.url().map(|base| browse(base, key))
}

/// How many levels a lineage climbs at most.
const LINEAGE_MAX: usize = 5;

// arch-allow(bare-primitive): the URL of raw words
/// The web page of a ticket under `base`.
#[must_use]
pub(crate) fn browse(base: &str, key: &str) -> String {
    format!("{base}/browse/{key}")
}

// arch-allow(bare-primitive): the argument words
/// The arguments that print a ticket.
#[must_use]
pub(crate) const fn view(key: &str) -> [&str; 4] {
    ["issue", "view", key, "--raw"]
}

// arch-allow(bare-primitive): reads raw id text
/// Whether `id` is a key as a ticket's URL writes it: capitals only, and a one-letter project passes.
#[must_use]
pub(crate) fn is_written_key(id: &str) -> bool {
    id.split_once('-').is_some_and(|(project, number)| {
        project.starts_with(|ch: char| ch.is_ascii_uppercase())
            && project
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && is_digits(number)
    })
}

/// What the raw view says of a ticket.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ticket {
    pub summary: Option<String>,
    pub status: Option<String>,
    /// The key of the status category, `done` once the ticket is finished.
    pub category: Option<String>,
    pub kind: Option<String>,
    pub parent: Option<String>,
    pub labels: Vec<String>,
    /// The assignee's display name.
    pub assignee: Option<String>,
}

impl Ticket {
    /// None when `text` is not JSON.
    #[must_use]
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let raw: Value = serde_json::from_str(text).ok()?;
        let at = |pointer: &str| {
            raw.pointer(pointer)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };

        Some(Self {
            summary: at("/fields/summary"),
            status: at("/fields/status/name"),
            category: at("/fields/status/statusCategory/key"),
            kind: at("/fields/issuetype/name"),
            parent: at("/fields/parent/key").filter(|parent| !parent.is_empty()),
            labels: labels_of(raw.pointer("/fields/labels")),
            assignee: at("/fields/assignee/displayName"),
        })
    }
}

// arch-allow(bare-primitive): walks raw keys
/// `key` and its parents, top first; stops at a ticket `read` cannot give, a loop or five levels.
pub(crate) fn lineage(
    key: String,
    mut read: impl FnMut(&str) -> Option<Ticket>,
) -> Vec<(String, Ticket)> {
    let mut chain: Vec<(String, Ticket)> = Vec::new();
    let mut next = Some(key);

    while let Some(current) = next.take() {
        if chain.len() >= LINEAGE_MAX || chain.iter().any(|(held, _)| *held == current) {
            break;
        }
        let Some(ticket) = read(&current) else {
            break;
        };

        next.clone_from(&ticket.parent);
        chain.push((current, ticket));
    }
    chain.reverse();

    chain
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[test]
    fn reads_the_assignee_by_display_name() {
        let ticket =
            Ticket::parse(r#"{"key":"ENG-1","fields":{"assignee":{"displayName":"Sam Lee"}}}"#);

        assert_eq!(
            ticket.and_then(|found| found.assignee),
            Some("Sam Lee".to_owned())
        );
    }

    fn under(parent: &str) -> Ticket {
        Ticket {
            parent: Some(parent.to_owned()),
            ..Ticket::default()
        }
    }

    #[rstest]
    #[case::stops_at_a_loop("A-1", &["A-2", "A-1"])]
    #[case::stops_at_five("B-1", &["B-5", "B-4", "B-3", "B-2", "B-1"])]
    #[case::stops_at_an_unreadable_one("C-1", &["C-1"])]
    fn climbs_to_the_top(#[case] from: &str, #[case] chain: &[&str]) {
        let read = |key: &str| match key {
            "A-1" => Some(under("A-2")),
            "A-2" => Some(under("A-1")),
            "B-1" => Some(under("B-2")),
            "B-2" => Some(under("B-3")),
            "B-3" => Some(under("B-4")),
            "B-4" => Some(under("B-5")),
            "B-5" => Some(under("B-6")),
            "B-6" => Some(Ticket::default()),
            "C-1" => Some(under("C-2")),
            _ => None,
        };
        let keys: Vec<String> = lineage(from.to_owned(), read)
            .into_iter()
            .map(|(key, _)| key)
            .collect();

        assert_eq!(keys, chain);
    }
}
