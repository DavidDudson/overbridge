//! The top screen's panels and whether they have the keyboard.

use crate::top_state::TopState;

#[derive(Default)]
pub(super) struct TopPanels {
    pub(super) shown: Option<TopState>,
    /// The panels of a screen that draws none, still fed by their reads.
    pub(super) parked: Option<TopState>,
    pub(super) focused: bool,
}

impl TopPanels {
    /// The shown panels, while they are `ws`'s.
    pub(super) fn shown_for(&self, ws: &str) -> Option<&TopState> {
        self.shown.as_ref().filter(|top| top.host.ws() == ws)
    }
}
