//! Why a workspace is held, worded for the card, the hover card and the workspace view.

/// Picks the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldKind {
    Frozen,
    Blocked,
    Gone,
    Pressure,
    Review,
    Check,
    Inbox,
    Asleep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldWait {
    pub text: String,
    pub url: Option<String>,
    /// A workspace to go to.
    pub ws: Option<String>,
    /// Opens the Checks screen.
    pub checks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldFace {
    pub kind: HoldKind,
    /// The card's line.
    pub label: String,
    pub why: &'static str,
    pub waits: Vec<HoldWait>,
    pub thaws: &'static str,
    /// Epoch ms.
    pub since: Option<u64>,
    /// A person may thaw it.
    pub thaw: bool,
}
