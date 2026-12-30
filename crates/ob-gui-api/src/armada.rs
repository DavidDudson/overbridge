use std::collections::{BTreeMap, BTreeSet};

/// One armada's head in the workspace list, its items counted by where they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArmadaHead {
    pub name: String,
    /// When the armada was created, 0 when the server gives none.
    pub created: u64,
    /// The workspaces of its items that have not landed.
    pub members: BTreeSet<String>,
    pub total: usize,
    /// Merged or dropped.
    pub landed: usize,
    pub pr_open: usize,
    pub running: usize,
    pub stalled: usize,
    pub paused: bool,
    /// Why each stalled member is, by workspace; empty text when the server gives no reason.
    pub stalls: BTreeMap<String, String>,
    /// The workspace of the item the armada finishes first.
    pub focus: Option<String>,
}

impl ArmadaHead {
    #[must_use]
    pub const fn finished(&self) -> bool {
        self.total > 0 && self.landed == self.total
    }
}
