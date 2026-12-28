//! What the header says about a workspace's running and queued checks: one icon each, and the
//! table their popover draws. No window and no clock: `now` comes in.

use ob_gui_api::Token;
use ob_gui_views::{CheckIcon, FetchError, ViewKey};
use ob_proto::gui::checks::CheckOutcome;
use ob_proto::gui::ws_checks::{WsCheck, WsCheckRun, WsChecks};
use ob_units::{Millis, ShortSpan};

use crate::fleet::age;

/// Icons drawn before the rest are counted.
const ICONS: usize = 5;

const UNKNOWN: &str = "-";

/// What was last read for the shown workspace.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    ws: String,
    read: WsChecks,
}

impl Held {
    pub(crate) fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            read: WsChecks::default(),
        }
    }

    /// True when what is shown changed. A failed read keeps what was shown.
    pub(crate) fn read(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        if !matches!(key, ViewKey::WsChecks(ws) if *ws == self.ws) {
            return false;
        }
        let parsed = body
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|text| {
                serde_json::from_str::<WsChecks>(text).map_err(|error| error.to_string())
            })
            .inspect_err(|why| log::warn!("header checks: {why}"));

        parsed.is_ok_and(|read| {
            let changed = read != self.read;
            self.read = read;

            changed
        })
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.read.checks.is_empty()
    }

    pub(crate) fn strip(&self) -> Strip {
        Strip {
            icons: self
                .read
                .checks
                .iter()
                .take(ICONS)
                .map(|check| (CheckIcon::of(&check.check), token_of(check)))
                .collect(),
            more: self.read.checks.len().saturating_sub(ICONS),
        }
    }

    pub(crate) fn table(&self, now_ms: u64) -> Table {
        Table {
            active: self
                .read
                .checks
                .iter()
                .map(|check| active_row(check, now_ms))
                .collect(),
            recent: self
                .read
                .recent
                .iter()
                .map(|run| recent_row(run, now_ms))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Strip {
    pub(crate) icons: Vec<(CheckIcon, Token)>,
    pub(crate) more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) icon: CheckIcon,
    pub(crate) token: Token,
    pub(crate) command: String,
    pub(crate) cells: [String; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) active: Vec<Row>,
    pub(crate) recent: Vec<Row>,
}

pub(crate) const ACTIVE_HEADS: [&str; 4] = ["State", "Queued for", "Starts in", "Done in"];
pub(crate) const RECENT_HEADS: [&str; 4] = ["Result", "Waited", "Took", "Last run"];

const fn token_of(check: &WsCheck) -> Token {
    if check.running_since_ms.is_some() {
        Token::StatusRunning
    } else {
        Token::InkMuted
    }
}

fn span(ms: u64) -> String {
    ShortSpan::from(Millis::from(ms)).to_string()
}

/// Time left until `at`; `~` marks an estimate taken from similar commands.
fn left(at: Option<u64>, similar: bool, now_ms: u64) -> String {
    at.map_or_else(
        || UNKNOWN.to_owned(),
        |at| match at.saturating_sub(now_ms) {
            0 => "due".to_owned(),
            ms if similar => format!("~{}", span(ms)),
            ms => span(ms),
        },
    )
}

fn active_row(check: &WsCheck, now_ms: u64) -> Row {
    let waited_until = check.running_since_ms.unwrap_or(now_ms);
    let state = check.running_since_ms.map_or_else(
        || "queued".to_owned(),
        |since| format!("running {}", span(now_ms.saturating_sub(since))),
    );
    let starts = if check.running_since_ms.is_some() {
        "started".to_owned()
    } else {
        left(check.start_at_ms, false, now_ms)
    };

    Row {
        icon: CheckIcon::of(&check.check),
        token: token_of(check),
        command: check.check.clone(),
        cells: [
            state,
            span(waited_until.saturating_sub(check.queued_at_ms)),
            starts,
            left(check.done_at_ms, check.similar, now_ms),
        ],
    }
}

const fn outcome_of(outcome: CheckOutcome) -> (&'static str, Token) {
    match outcome {
        CheckOutcome::Passed => ("passed", Token::StatusDone),
        CheckOutcome::Failed => ("failed", Token::StatusFailed),
        CheckOutcome::TimedOut => ("timed out", Token::StatusFailed),
        CheckOutcome::Stalled => ("stalled", Token::StatusFailed),
        CheckOutcome::MissingTool => ("no tool", Token::StatusFailed),
        CheckOutcome::Replayed => ("replayed fail", Token::StatusFailed),
        CheckOutcome::NeverRan => ("gave up", Token::StatusAttention),
        CheckOutcome::Killed => ("killed", Token::InkMuted),
        CheckOutcome::Reused => ("reused", Token::InkMuted),
        CheckOutcome::Unknown => ("unknown", Token::InkMuted),
    }
}

fn recent_row(run: &WsCheckRun, now_ms: u64) -> Row {
    let (word, token) = outcome_of(run.outcome);
    let ago = match age(now_ms.saturating_sub(run.ended_at_ms) / 1000).as_str() {
        "now" => "just now".to_owned(),
        age => format!("{age} ago"),
    };

    Row {
        icon: CheckIcon::of(&run.check),
        token,
        command: run.check.clone(),
        cells: [word.to_owned(), span(run.waited_ms), span(run.ran_ms), ago],
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const BODY: &str = include_str!("../../../proto/fixtures/gui/gui-ws-checks.full.json");
    const NOW: u64 = 1_790_000_060_000;

    fn loaded() -> Held {
        let mut held = Held::new("w1");
        assert!(held.read(&ViewKey::WsChecks("w1".to_owned()), &Ok(BODY.to_owned())));

        held
    }

    fn cells(rows: &[Row]) -> Vec<[&str; 4]> {
        rows.iter()
            .map(|row| row.cells.each_ref().map(String::as_str))
            .collect()
    }

    #[test]
    fn the_table_counts_waits_and_estimates_from_now() {
        let table = loaded().table(NOW);

        assert_eq!(
            cells(&table.active),
            [
                ["running 30s", "30s", "started", "1m00s"],
                ["queued", "50s", "1m00s", "~1m40s"],
            ]
        );
        assert_eq!(
            cells(&table.recent),
            [
                ["passed", "12s", "45s", "2m ago"],
                ["failed", "0ms", "8.0s", "17m ago"],
            ]
        );
    }

    #[test]
    fn another_workspaces_reply_and_a_failed_read_change_nothing() {
        let mut held = loaded();

        assert!(!held.read(&ViewKey::WsChecks("w2".to_owned()), &Ok("{}".to_owned())));
        assert!(!held.read(&ViewKey::WsChecks("w1".to_owned()), &Ok("nope".to_owned())));
        assert!(!held.is_empty());
    }
}
