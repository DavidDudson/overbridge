//! `prsModel` of `src/gui-model.ts`.

use ob_proto::gui::{PrRow, Prs};
use serde::Deserialize;

/// The inputs of `GET /view/prs/<kind>`: the list's kind (`prs` or `reviews`), when it was read, and its rows. A row
/// field beyond the model's is read past, which is the projection `prsModel` does by hand.
#[derive(Debug, Clone, Deserialize)]
pub struct PrsInput {
    pub kind: String,
    pub at: u64,
    pub rows: Vec<PrRow>,
}

/// A PR list as the GUI reads it.
#[must_use]
pub fn prs(input: PrsInput) -> Prs {
    Prs {
        kind: input.kind,
        at: input.at,
        rows: input.rows,
    }
}
