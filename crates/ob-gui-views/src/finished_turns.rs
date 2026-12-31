//! The Finished summary's turn log: the reads, the picked turn and each row's words.

use ob_proto::gui::{FinishedTurn, FinishedTurnText, FinishedTurns, TurnFile};
use ob_time::duration::brief_millis;

use crate::fetch::Fetch;
use crate::finished::UNRECORDED;
use crate::key::{ViewKey, plain};
use crate::slot::Slot;
use crate::turns_pane::compact;

const GONE: &str = "The conversation is gone; only these figures are kept.";

/// What a press in the log asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnAct {
    /// Opens the turn that started then, or closes it.
    Toggle(u64),
    /// Reads the open turn's text.
    Read,
}

/// One turn in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnLogRow {
    pub at: u64,
    pub prompt: String,
    pub ending: Option<String>,
    pub time: String,
    pub context: String,
    pub tools: String,
    pub checks: String,
    pub failed: bool,
    pub diff: String,
}

/// What an open turn shows under its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenTurn<'a> {
    pub files: Vec<String>,
    /// Whether the conversation still holds the turn.
    pub readable: bool,
    /// Asked for and not yet read.
    pub reading: bool,
    /// The turn's text once read; empty when the conversation went since the list was read.
    pub text: Option<&'a [String]>,
}

#[derive(Debug, Default)]
pub struct TurnLog {
    turns: Slot<FinishedTurns>,
    open: Option<u64>,
    /// The open turn's text was asked for.
    wanted: bool,
    text: Slot<FinishedTurnText>,
    lines: Option<Vec<String>>,
}

fn files_line(file: &TurnFile) -> String {
    format!(
        "{}/{} +{} \u{2212}{}",
        plain(&file.repo),
        plain(&file.path),
        file.added,
        file.deleted
    )
}

fn diff(files: Option<&[TurnFile]>) -> String {
    files.map_or_else(
        || UNRECORDED.to_owned(),
        |files| {
            let added: u64 = files.iter().map(|file| file.added).sum();
            let deleted: u64 = files.iter().map(|file| file.deleted).sum();

            format!("+{added} \u{2212}{deleted}")
        },
    )
}

fn row(turn: &FinishedTurn) -> TurnLogRow {
    let context = turn.context_added.map_or_else(
        || UNRECORDED.to_owned(),
        |added| {
            let sign = if added < 0 { "\u{2212}" } else { "+" };

            format!("{sign}{} context", compact(added.unsigned_abs()))
        },
    );
    let calls: u64 = turn.tools.iter().map(|tool| tool.calls).sum();
    let checks = turn.checks.map_or_else(
        || "no check".to_owned(),
        |checks| match checks.failed {
            0 => format!("{} passed", checks.run),
            failed => format!("{failed} of {} failed", checks.run),
        },
    );

    TurnLogRow {
        at: turn.at,
        prompt: turn
            .prompt
            .as_deref()
            .map_or_else(|| "prompt not kept".to_owned(), plain),
        ending: turn.ending.as_deref().map(plain),
        time: brief_millis(turn.ended_at.saturating_sub(turn.at)),
        context,
        tools: if calls == 1 {
            "1 tool call".to_owned()
        } else {
            format!("{calls} tool calls")
        },
        checks,
        failed: turn.checks.is_some_and(|checks| checks.failed > 0),
        diff: diff(turn.files.as_deref()),
    }
}

impl TurnLog {
    /// Returns whether to redraw.
    pub(crate) fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if matches!(key, ViewKey::FinishedTurns(_)) {
            return self.turns.refresh(fetch, key);
        }
        let asked =
            matches!(key, ViewKey::FinishedTurn(_, at) if self.wanted && self.open == Some(*at));
        let changed = asked && self.text.refresh(fetch, key);
        if changed {
            self.lines = self
                .text
                .model()
                .map(|text| text.lines.iter().map(|line| plain(line)).collect());
        }

        changed
    }

    /// The turns in order; none until read.
    #[must_use]
    pub fn rows(&self) -> Option<Vec<TurnLogRow>> {
        self.turns
            .model()
            .map(|found| found.turns.iter().map(row).collect())
    }

    /// The open turn, when `at` names it.
    #[must_use]
    pub fn opened(&self, at: u64) -> Option<OpenTurn<'_>> {
        let turn = self
            .turns
            .model()
            .filter(|_| self.open == Some(at))?
            .turns
            .iter()
            .find(|turn| turn.at == at)?;

        Some(OpenTurn {
            files: turn.files.as_deref().map_or_else(
                || vec![format!("Files {UNRECORDED}")],
                |files| {
                    if files.is_empty() {
                        vec!["No files changed.".to_owned()]
                    } else {
                        files.iter().map(files_line).collect()
                    }
                },
            ),
            readable: turn.readable,
            reading: self.wanted && self.lines.is_none() && self.text.error().is_none(),
            text: self.lines.as_deref(),
        })
    }

    /// Why no turn can be read: every one of them lost its text.
    #[must_use]
    pub fn gone(&self) -> Option<&'static str> {
        let turns = &self.turns.model()?.turns;

        (!turns.is_empty() && turns.iter().all(|turn| !turn.readable)).then_some(GONE)
    }

    /// The words for one turn whose text is gone.
    #[must_use]
    pub const fn gone_line() -> &'static str {
        GONE
    }

    pub(crate) fn digest(&self, agent_ms: Option<u64>) -> String {
        let Some(found) = self.turns.model() else {
            return if self.turns.error().is_some() {
                UNRECORDED.to_owned()
            } else {
                "reading\u{2026}".to_owned()
            };
        };
        let count = match found.turns.len() {
            0 => return UNRECORDED.to_owned(),
            1 => "1 turn".to_owned(),
            count => format!("{count} turns"),
        };

        agent_ms.map_or_else(
            || count.clone(),
            |ms| format!("{count} \u{b7} {} agent", brief_millis(ms)),
        )
    }

    pub(crate) fn act(&mut self, act: TurnAct) {
        match act {
            TurnAct::Toggle(at) => {
                self.open = (self.open != Some(at)).then_some(at);
                self.wanted = false;
                self.text = Slot::new();
                self.lines = None;
            }
            TurnAct::Read => self.wanted = self.open.is_some(),
        }
    }

    /// The reads it shows of `ws`.
    pub(crate) fn keys<'a>(&'a self, ws: &'a str) -> impl Iterator<Item = ViewKey> + 'a {
        let text = self
            .open
            .filter(|_| self.wanted)
            .map(|at| ViewKey::FinishedTurn(ws.to_owned(), at));

        std::iter::once(ViewKey::FinishedTurns(ws.to_owned())).chain(text)
    }

    /// Those of [`Self::keys`] not read yet.
    pub(crate) fn unread<'a>(&'a self, ws: &'a str) -> impl Iterator<Item = ViewKey> + 'a {
        let turns = self.turns.model().is_none() && self.turns.error().is_none();
        let text = self.text.model().is_none() && self.text.error().is_none();

        self.keys(ws).filter(move |key| {
            if matches!(key, ViewKey::FinishedTurn(..)) {
                text
            } else {
                turns
            }
        })
    }

    pub(crate) fn errors(&self) -> impl Iterator<Item = &str> {
        self.turns.error().into_iter().chain(self.text.error())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::fetch::FetchError;

    const TURNS: &str = include_str!("../../../proto/fixtures/gui/gui-finished-turns.full.json");
    const TEXT: &str = include_str!("../../../proto/fixtures/gui/gui-finished-turn.full.json");
    const PRUNED: &str =
        r#"{"ws":"w1","turns":[{"at":5,"endedAt":65005,"contextAdded":-1200,"readable":false}]}"#;

    struct Served(&'static str);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    fn read(json: &'static str) -> TurnLog {
        let mut log = TurnLog::default();
        log.refresh(&Served(json), &ViewKey::FinishedTurns("w1".to_owned()));
        log
    }

    #[test]
    fn a_pruned_turn_keeps_its_figures_and_says_the_text_is_gone() {
        let log = read(PRUNED);

        assert_eq!(
            log.rows().unwrap_or_default(),
            [TurnLogRow {
                at: 5,
                prompt: "prompt not kept".to_owned(),
                ending: None,
                time: "1m05s".to_owned(),
                context: "\u{2212}1k context".to_owned(),
                tools: "0 tool calls".to_owned(),
                checks: "no check".to_owned(),
                failed: false,
                diff: "not recorded".to_owned(),
            }]
        );
        assert_eq!(log.gone(), Some(GONE));
        assert_eq!(log.digest(None), "1 turn");
    }

    #[test]
    fn a_turn_text_is_read_only_once_asked_and_goes_with_the_turn() {
        let mut log = read(TURNS);
        let key = ViewKey::FinishedTurn("w1".to_owned(), 1000);
        assert_eq!(log.unread("w1").count(), 0);
        log.act(TurnAct::Toggle(1000));
        assert!(!log.refresh(&Served(TEXT), &key));

        log.act(TurnAct::Read);
        assert_eq!(
            log.unread("w1").collect::<Vec<_>>(),
            std::slice::from_ref(&key)
        );
        assert!(log.refresh(&Served(TEXT), &key));
        assert!(
            log.opened(1000)
                .is_some_and(|open| open.text.is_some_and(|text| !text.is_empty()))
        );

        log.act(TurnAct::Toggle(100_000));
        assert_eq!(log.opened(100_000).and_then(|open| open.text), None);
        assert_eq!(log.opened(1000), None);
    }
}
