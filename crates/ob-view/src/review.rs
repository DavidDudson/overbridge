use ob_proto::gui::{Review, ReviewRow};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<ReviewRow>,
}

#[must_use]
pub fn review(input: Input) -> Review {
    Review { rows: input.rows }
}
