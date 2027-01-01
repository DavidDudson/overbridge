//! Perf's Check runs: the daemon's finished checks, newest first.

use ob_gui_api::Token;
use ob_proto::gui::checks::{Checks, Row as ChecksRow, SortValue};
use ob_proto::gui::perf::{PerfChip, PerfMarks};
use ob_table::{CallFilter, FilterKind, duration_text};

use crate::checks_pane::token;
use crate::table::{Cell, Column, Kind, Row, Value};

/// The daemon sends at most this many runs.
const LIMIT: usize = 500;

pub(crate) const COLUMNS: [Column; 7] = [
    Column {
        title: "Finished",
        kind: Kind::Number,
    },
    Column {
        title: "Check",
        kind: Kind::Check,
    },
    Column {
        title: "Workspace",
        kind: Kind::Text,
    },
    Column {
        title: "Result",
        kind: Kind::Text,
    },
    Column {
        title: "Took",
        kind: Kind::Number,
    },
    Column {
        title: "Queued",
        kind: Kind::Number,
    },
    Column {
        title: "Context",
        kind: Kind::Number,
    },
];

/// The run time past which a check is slow; `t` steps it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slow(CallFilter);

impl Default for Slow {
    fn default() -> Self {
        Self(CallFilter {
            kind: FilterKind::Slow,
            ..CallFilter::default()
        })
    }
}

impl Slow {
    pub(crate) fn next(self) -> Self {
        self.0.next_threshold().map_or(self, Self)
    }

    fn label(self) -> String {
        duration_text(self.0.slow_ms)
    }

    pub(crate) fn note(self, held: usize) -> String {
        let cut = if held >= LIMIT {
            format!(" \u{b7} newest {LIMIT} runs only")
        } else {
            String::new()
        };

        format!("Slow is over {}{cut}", self.label())
    }
}

/// A sort figure as the table holds it. The daemon negates the finish time, so its size is taken.
fn number(value: Option<&SortValue>) -> Option<Value> {
    match value? {
        SortValue::Number(figure) => format!("{:.0}", figure.get().abs())
            .parse()
            .ok()
            .map(Value::Number),
        SortValue::Text(text) => Some(Value::Text(text.clone())),
    }
}

/// The model's cells are ended, workspace, repo, result, wait, run, context and command.
fn row(run: &ChecksRow) -> Row {
    let cell = |at: usize, token: Token| Cell {
        value: number(run.sort.get(at).and_then(Option::as_ref)),
        text: run.cells.get(at).cloned().unwrap_or_default(),
        token,
        hover: None,
    };

    Row {
        id: run.key.clone(),
        cells: vec![
            cell(0, Token::InkMuted),
            cell(7, token(run.tone)),
            cell(1, Token::Ink),
            cell(3, token(run.tone)),
            cell(5, Token::InkMuted),
            cell(4, Token::InkMuted),
            cell(6, Token::InkMuted),
        ],
    }
}

fn marks(run: &ChecksRow, slow: Slow) -> PerfMarks {
    let over = run.ms.is_some_and(|ms| ms > slow.0.slow_ms);
    let problem = match (run.failed, run.retried, over) {
        (true, ..) => Some("Failed".to_owned()),
        (false, true, _) => Some("Retried".to_owned()),
        (false, false, true) => Some(format!("Over {}", slow.label())),
        (false, false, false) => None,
    };
    let chips = [
        over.then_some(PerfChip::Slow),
        run.failed.then_some(PerfChip::Failed),
        run.retried.then_some(PerfChip::Retried),
    ];

    PerfMarks {
        problem,
        chips: chips.into_iter().flatten().collect(),
    }
}

pub(crate) fn rows(model: &Checks, slow: Slow) -> Vec<(Row, PerfMarks)> {
    model
        .rows
        .iter()
        .map(|run| (row(run), marks(run, slow)))
        .collect()
}
