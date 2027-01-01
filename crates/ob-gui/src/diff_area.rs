//! The diff pane's own state: the panes, the column beside the agent, what lies over them and what
//! failed.

use super::{DiffColumn, DiffHeader, DiffOver, Diffs};

/// A workspace and why something failed there.
type Failed = Option<(String, String)>;

pub(super) struct DiffArea {
    pub(super) diffs: Diffs,
    pub(super) column: DiffColumn,
    pub(super) over: DiffOver,
    pub(super) header: DiffHeader,
    /// A file to open once the window is at hand.
    pub(super) edit_request: Option<super::diff_open::Asked>,
    pub(super) error: Failed,
    /// The diff it showed stays up.
    pub(super) switch_error: Failed,
}

impl DiffArea {
    pub(super) fn new(diffs: Diffs, column: DiffColumn, header: DiffHeader) -> Self {
        Self {
            diffs,
            column,
            over: DiffOver::default(),
            header,
            edit_request: None,
            error: None,
            switch_error: None,
        }
    }

    pub(super) fn clear_errors(&mut self) {
        self.error = None;
        self.switch_error = None;
    }
}
