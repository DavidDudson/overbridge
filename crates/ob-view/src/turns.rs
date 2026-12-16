//! `turnsModel` of `src/gui-model.ts`.

use ob_proto::gui::{Turn, TurnFile, Turns};
use serde::Deserialize;

/// What the turns view reads of a ring entry; its start and end trees are not shown.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RingTurnIn {
    pub at: u64,
    #[serde(default)]
    pub ended_at: Option<u64>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub files: Option<Vec<TurnFile>>,
}

/// The inputs of `GET /view/turns/<ws>`: the workspace's turn ring, oldest first.
#[derive(Debug, Clone, Deserialize)]
pub struct TurnsInput {
    pub ws: String,
    pub ring: Vec<RingTurnIn>,
}

/// The turns of `ws`; a turn with no recorded files lists none.
#[must_use]
pub fn turns(input: TurnsInput) -> Turns {
    Turns {
        ws: input.ws,
        turns: input
            .ring
            .into_iter()
            .map(|item| Turn {
                at: item.at,
                ended_at: item.ended_at,
                prompt: item.prompt,
                files: item.files.unwrap_or_default(),
            })
            .collect(),
    }
}
