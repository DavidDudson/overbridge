//! `worklistModel` of `src/gui-model.ts`.

use ob_proto::gui::Worklist;
use serde::Deserialize;

/// The inputs of `GET /view/worklist`: `worklist.json`. A row's fields beyond the model's are read past, which is
/// the projection `worklistModel` does by hand.
#[derive(Debug, Clone, Deserialize)]
pub struct WorklistInput {
    pub cache: Worklist,
}

/// The cached list as the GUI reads it.
#[must_use]
pub fn worklist(input: WorklistInput) -> Worklist {
    input.cache
}
