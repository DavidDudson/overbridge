//! What the `@checks` screen draws, decided without a toolkit.

use ob_gui_api::Token;
use ob_gui_api::control_ids::{
    CHECKS_KILL, CHECKS_MOVE_BOTTOM, CHECKS_MOVE_DOWN, CHECKS_MOVE_TOP, CHECKS_MOVE_UP, ControlId,
};

use crate::checks_trends::LegendEntry;

use crate::chart::Graph;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckAct {
    Top,
    Up,
    Down,
    Bottom,
    Kill,
}

impl CheckAct {
    #[must_use]
    pub const fn control(self) -> ControlId {
        match self {
            Self::Top => CHECKS_MOVE_TOP,
            Self::Up => CHECKS_MOVE_UP,
            Self::Down => CHECKS_MOVE_DOWN,
            Self::Bottom => CHECKS_MOVE_BOTTOM,
            Self::Kill => CHECKS_KILL,
        }
    }

    pub const MOVES: [Self; 4] = [Self::Top, Self::Up, Self::Down, Self::Bottom];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Bottom => "Bottom",
            Self::Kill => "Kill",
        }
    }

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Top => "T",
            Self::Up => "K",
            Self::Down => "J",
            Self::Bottom => "B",
            Self::Kill => "d",
        }
    }
}

/// The buttons a row offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowActs {
    None,
    Kill,
    MoveAndKill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckTile {
    pub label: &'static str,
    pub value: String,
    pub token: Token,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckHead {
    pub title: String,
    pub numeric: bool,
    /// Whether descending, when the table is sorted by this column.
    pub sorted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckLine {
    pub id: String,
    pub cells: Vec<String>,
    /// The cell that stands for another text, and that text, shown on hover.
    pub hover: Option<(usize, String)>,
    pub token: Token,
    /// The colour of the check's icon: its result.
    pub icon: Token,
    pub selected: bool,
    pub acts: RowActs,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChecksScreen {
    pub tabs: [&'static str; 7],
    pub tab: usize,
    /// The window picked, on a view that has one.
    pub window: Option<usize>,
    /// Each filter's name and whether it applies.
    pub filters: Vec<(&'static str, bool)>,
    /// The threshold button's words, on a filter that has one.
    pub threshold: Option<String>,
    pub status: String,
    pub message: String,
    pub fault: Option<String>,
    /// The kill that waits for an answer.
    pub confirming: Option<String>,
    pub tiles: Vec<CheckTile>,
    pub graphs: Option<Vec<Graph>>,
    /// The choices of the split or grouping toggle.
    pub splits: &'static [&'static str],
    /// The choice picked, when the toggle is shown.
    pub split: Option<usize>,
    /// The toggle goes before the filters, so a narrow window keeps it.
    pub split_leads: bool,
    pub legend: Vec<LegendEntry>,
    pub columns: Vec<CheckHead>,
    /// The column of check commands, drawn after their icons; a list of calls has none.
    pub command: Option<usize>,
    pub rows: Vec<CheckLine>,
    /// Said in place of the rows.
    pub empty: Option<String>,
}
