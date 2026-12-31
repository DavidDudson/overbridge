//! What waits for the running turn to end: messages, one a turn, and a model or effort pick.

use std::collections::VecDeque;

#[derive(Debug, Default)]
pub(super) struct Queue {
    pub(super) waiting: VecDeque<String>,
    /// Stopped: what waits stays until the user sends again.
    pub(super) held: bool,
    /// The turn that runs was interrupted here, so its end is no failure.
    pub(super) interrupting: bool,
    /// The newest pick made mid-turn.
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
}
