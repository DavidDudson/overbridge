//! `reviewModel` of `src/gui-model.ts`.

use ob_proto::gui::{Review, ReviewRow};
use serde::Deserialize;

/// The inputs of `GET /view/review`: the workspaces ready for local review (`localReviewRows`), in the order it lists them.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<ReviewRow>,
}

/// The local review rows as the GUI reads them.
#[must_use]
pub fn review(input: Input) -> Review {
    Review { rows: input.rows }
}
