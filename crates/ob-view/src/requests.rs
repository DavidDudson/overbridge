//! Requests stay user-only, never an agent tool (`tests/golden.rs` fails if one joins the tool tables). The digest binds
//! a decision to what was shown.

use std::cmp::Reverse;

use ob_proto::gui::{DecidedRow, RequestOutcome, RequestRow, Requests, RuleRow};
use ob_request::shown;
use serde::Deserialize;

const DECIDED_PER_WORKSPACE: usize = 5;

/// Requests waiting on the user (pending, or a command to run by hand), oldest first; the reader chooses them.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<RequestRow>,
    #[serde(default)]
    pub history: Vec<History>,
    /// Open root config changes; obd reads them.
    #[serde(default)]
    pub rules: Vec<RuleRow>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct History {
    pub ws: String,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Event {
    pub at: u64,
    pub event: String,
    pub program: String,
    #[serde(default)]
    pub decision: Option<String>,
}

fn outcome(event: &Event) -> Option<RequestOutcome> {
    match event.event.as_str() {
        "approved" if event.decision.as_deref() == Some("allowed") => None,
        "approved" => Some(RequestOutcome::Approved),
        "denied" => Some(RequestOutcome::Denied),
        "refused" => Some(RequestOutcome::Refused),
        _ => None,
    }
}

fn printable(text: &str) -> String {
    let quoted = shown::escape_arg(text);

    quoted
        .get(1..quoted.len().saturating_sub(1))
        .unwrap_or_default()
        .to_owned()
}

fn decided(history: &History) -> impl Iterator<Item = DecidedRow> {
    history
        .events
        .iter()
        .rev()
        .filter_map(|event| {
            Some(DecidedRow {
                ws: history.ws.clone(),
                program: printable(&event.program),
                outcome: outcome(event)?,
                at: event.at,
            })
        })
        .take(DECIDED_PER_WORKSPACE)
}

#[must_use]
pub fn requests(input: Input) -> Requests {
    let mut rows: Vec<DecidedRow> = input.history.iter().flat_map(decided).collect();

    rows.sort_by_key(|row| Reverse(row.at));

    Requests {
        rows: input.rows,
        decided: rows,
        rules: input.rules,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn event(at: u64, name: &str, decision: Option<&str>) -> Event {
        Event {
            at,
            event: name.to_owned(),
            program: "vault".to_owned(),
            decision: decision.map(str::to_owned),
        }
    }

    #[test]
    fn a_workspace_lists_its_newest_five_decisions_and_no_run_results() {
        let events = vec![
            event(1, "denied", None),
            event(2, "approved", Some("once")),
            event(3, "ran", Some("once")),
            event(4, "approved", Some("allowed")),
            event(5, "refused", Some("once")),
            event(6, "denied", None),
            event(7, "approved", Some("workspace")),
        ];

        let model = requests(Input {
            rows: Vec::new(),
            history: vec![History {
                ws: "ws1".to_owned(),
                events,
            }],
            rules: Vec::new(),
        });

        assert_eq!(
            model
                .decided
                .iter()
                .map(|row| (row.at, row.outcome.as_str()))
                .collect::<Vec<_>>(),
            [
                (7, "approved"),
                (6, "denied"),
                (5, "refused"),
                (2, "approved"),
                (1, "denied"),
            ]
        );
    }

    #[test]
    fn a_program_name_cannot_carry_a_control_character() {
        let program = ['v', char::from(27), 'x'].iter().collect::<String>();

        assert!(!printable(&program).chars().any(char::is_control));
    }
}
