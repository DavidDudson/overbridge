//! The requests inbox model.
//!
//! Requests stay user-only: this view is served on the user's socket to the user's GUI. It is never an agent tool
//! (`tests/golden.rs` fails if a request-listing command joins the tool tables), and it carries the digest a decision
//! is bound to, so the user approves what the view showed.

use ob_proto::gui::{RequestRow, Requests};
use serde::Deserialize;

/// The inputs of `GET /view/requests`.
///
/// The requests wait on the user (pending, or a command to run by hand), oldest first. The reader chooses them.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub rows: Vec<RequestRow>,
}

/// The waiting requests as the inbox lists them.
#[must_use]
pub fn requests(input: Input) -> Requests {
    Requests { rows: input.rows }
}
