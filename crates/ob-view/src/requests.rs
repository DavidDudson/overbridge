//! Requests stay user-only, never an agent tool (`tests/golden.rs` fails if one joins the tool tables). The digest binds
//! a decision to what was shown.

use ob_proto::gui::{RequestRow, Requests};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<RequestRow>,
}

#[must_use]
pub fn requests(input: Input) -> Requests {
    Requests { rows: input.rows }
}
