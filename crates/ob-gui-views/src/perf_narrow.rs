//! What a Perf table is narrowed to: the typed text, Problems only and the picked chips.

use std::collections::BTreeSet;

use ob_gui_api::Token;
use ob_proto::gui::perf::{PerfChip, PerfMarks};

use crate::perf_pane::PerfView;
use crate::perf_sessions::SessionsBy;
use crate::table::{Cell, Column, Kind, Row, Value};

pub(crate) const PROBLEM: Column = Column {
    title: "Problem",
    kind: Kind::Text,
};

pub(crate) const NO_MATCH: &str = "No rows match these filters";

/// The chips a view offers. A row matching any picked chip is shown.
pub(crate) const fn chips_of(view: PerfView, by: SessionsBy) -> &'static [PerfChip] {
    use PerfChip as Chip;

    match view {
        PerfView::Sessions => match by {
            SessionsBy::Workspace => &[Chip::WaitedOnYou, Chip::LowCacheHits, Chip::ContextFull],
            SessionsBy::Repo => &[],
        },
        PerfView::Usage => &[Chip::BusyNow, Chip::OverMemory],
        PerfView::Checks => &[Chip::Running, Chip::Waiting],
        PerfView::Commands => &[
            Chip::Failing,
            Chip::Spiky,
            Chip::Test,
            Chip::Build,
            Chip::Lint,
        ],
        PerfView::Calls => &[
            Chip::Slow,
            Chip::Failed,
            Chip::Retried,
            Chip::Large,
            Chip::Bash,
            Chip::Repl,
        ],
        PerfView::Denials => &[Chip::Guard, Chip::PermissionCheck],
        PerfView::Errors => &[Chip::New, Chip::LastHour],
        PerfView::CheckRuns => &[Chip::Slow, Chip::Failed, Chip::Retried],
        PerfView::Dashboard
        | PerfView::Machine
        | PerfView::Spawns
        | PerfView::Obd
        | PerfView::Routes
        | PerfView::CliCommands
        | PerfView::Trends
        | PerfView::Procs
        | PerfView::Controls
        | PerfView::Picks
        | PerfView::Stages
        | PerfView::Cycles
        | PerfView::Prs
        | PerfView::Tokens
        | PerfView::Skills
        | PerfView::Reclaimed
        | PerfView::Idle
        | PerfView::QueueHours
        | PerfView::CostTotals
        | PerfView::Findings => &[],
    }
}

/// Whether a view's rows can stand out, so it has a Problem column.
pub(crate) const fn has_problems(view: PerfView, by: SessionsBy) -> bool {
    match view {
        PerfView::Sessions => matches!(by, SessionsBy::Workspace),
        PerfView::Usage
        | PerfView::Checks
        | PerfView::CheckRuns
        | PerfView::Procs
        | PerfView::Commands
        | PerfView::Calls
        | PerfView::Denials
        | PerfView::Errors => true,
        PerfView::Dashboard
        | PerfView::Controls
        | PerfView::Picks
        | PerfView::Machine
        | PerfView::Spawns
        | PerfView::Obd
        | PerfView::Routes
        | PerfView::CliCommands
        | PerfView::Trends
        | PerfView::Stages
        | PerfView::Cycles
        | PerfView::Prs
        | PerfView::Tokens
        | PerfView::Skills
        | PerfView::Reclaimed
        | PerfView::Idle
        | PerfView::QueueHours
        | PerfView::CostTotals
        | PerfView::Findings => false,
    }
}

/// Whether a view lists rows the text filter narrows.
pub(crate) const fn has_text_filter(view: PerfView) -> bool {
    !matches!(
        view,
        PerfView::Dashboard | PerfView::Machine | PerfView::Obd | PerfView::Trends
    )
}

#[must_use]
pub const fn chip_label(chip: PerfChip) -> &'static str {
    match chip {
        PerfChip::WaitedOnYou => "Waited on you",
        PerfChip::LowCacheHits => "Low cache hits",
        PerfChip::ContextFull => "Context above 140k",
        PerfChip::BusyNow => "Busy now",
        PerfChip::OverMemory => "Over 5 GB",
        PerfChip::Failing => "Failing",
        PerfChip::Spiky => "Spiky",
        PerfChip::Test => "Test",
        PerfChip::Build => "Build",
        PerfChip::Lint => "Lint",
        PerfChip::Slow => "Slow",
        PerfChip::Failed => "Failed",
        PerfChip::Retried => "Retried",
        PerfChip::Large => "Large",
        PerfChip::Bash => "Bash",
        PerfChip::Repl => "REPL",
        PerfChip::Guard => "Guard",
        PerfChip::PermissionCheck => "Permission check",
        PerfChip::New => "New",
        PerfChip::LastHour => "Last hour",
        PerfChip::Running => "Running",
        PerfChip::Waiting => "Waiting",
        PerfChip::Unknown => "Other",
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Narrow {
    /// As typed.
    pub(crate) query: String,
    pub(crate) problems: bool,
    chips: BTreeSet<&'static str>,
}

impl Narrow {
    pub(crate) fn is_on(&self) -> bool {
        self.problems || !self.chips.is_empty() || !self.query.is_empty()
    }

    pub(crate) fn picked(&self, chip: PerfChip) -> bool {
        self.chips.contains(chip.as_str())
    }

    pub(crate) fn toggle(&mut self, chip: PerfChip) {
        if !self.chips.remove(chip.as_str()) {
            self.chips.insert(chip.as_str());
        }
    }

    /// Picks only the chip after the single picked one, then none.
    pub(crate) fn cycle(&mut self, offered: &[PerfChip]) {
        let next = offered
            .iter()
            .position(|chip| self.picked(*chip))
            .map_or(0, |at| at.saturating_add(1));
        self.chips = offered
            .get(next)
            .map(|chip| chip.as_str())
            .into_iter()
            .collect();
    }

    pub(crate) fn says(&self, texts: &[&str]) -> bool {
        let query = self.query.to_lowercase();

        query.is_empty()
            || texts
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
    }

    fn keeps(&self, row: &Row, marks: &PerfMarks) -> bool {
        let texts: Vec<&str> = row
            .cells
            .iter()
            .flat_map(|cell| std::iter::once(cell.text.as_str()).chain(cell.hover.as_deref()))
            .collect();

        (!self.problems || marks.problem.is_some())
            && (self.chips.is_empty() || marks.chips.iter().any(|chip| self.picked(*chip)))
            && (self.says(&texts)
                || marks
                    .problem
                    .as_deref()
                    .is_some_and(|why| self.says(&[why])))
    }

    /// The rows left, each with its Problem cell when `column` is set.
    pub(crate) fn apply(&self, rows: Vec<(Row, PerfMarks)>, column: bool) -> Vec<Row> {
        rows.into_iter()
            .filter(|(row, marks)| self.keeps(row, marks))
            .map(|(mut row, marks)| {
                if column {
                    row.cells.push(problem_cell(marks.problem.as_deref()));
                }
                row
            })
            .collect()
    }
}

pub(crate) fn problem_cell(problem: Option<&str>) -> Cell {
    let text = problem.unwrap_or_default().to_owned();

    Cell {
        value: problem.map(|why| Value::Text(why.to_owned())),
        text,
        token: Token::StatusAttention,
        hover: None,
    }
}

/// The filter controls of the shown view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolbar {
    pub query: String,
    /// The rows with a problem and whether only they show, when the view has problems.
    pub problems: Option<(usize, bool)>,
    /// Each chip with its row count and whether it is picked.
    pub chips: Vec<(PerfChip, usize, bool)>,
    /// Rows shown and rows held, while narrowed.
    pub shown: Option<(usize, usize)>,
}
