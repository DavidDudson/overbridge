use ob_proto::gui::{Review, ReviewRow};
use serde::Deserialize;

/// `GET /view/review`: the workspaces ready for local review, in listed order.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<ReviewRow>,
}

#[must_use]
pub fn review(input: Input) -> Review {
    Review { rows: input.rows }
}
