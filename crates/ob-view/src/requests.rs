//! `requestsModel` of `src/gui-model.ts`.
//!
//! Requests stay user-only: this view is the user's inbox, served on the user's socket to the user's GUI. It is never an
//! agent tool (`tests/golden.rs` fails if a request-listing command joins the tool tables), and it carries the digest a
//! decision is bound to, so what the user approves is what the view showed.

use ob_proto::gui::{RequestRow, Requests};
use serde::Deserialize;

/// The inputs of `GET /view/requests`.
///
/// The requests wait on the user (pending, or a command shown to be run by
/// hand), oldest first. Choosing them is the reader's job (`waitingRows`); a field beyond the model's is read past.
#[derive(Debug, Clone, Deserialize)]
pub struct RequestsInput {
    pub rows: Vec<RequestRow>,
}

/// The waiting requests as the inbox lists them.
#[must_use]
pub fn requests(input: RequestsInput) -> Requests {
    Requests { rows: input.rows }
}
