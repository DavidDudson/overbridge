//! What the lane and sort rules read of a sidebar card (`Entry` of `src/sidebar.ts`).

use std::collections::BTreeMap;

use ob_proto::agent::AgentState;
use ob_proto::gui::StateCard;
use serde::Deserialize;

/// The frame a card is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Section {
    #[serde(rename = "orchestration")]
    Orchestration,
    #[serde(rename = "workspaces")]
    Workspaces,
    #[serde(rename = "local review")]
    LocalReview,
    #[serde(rename = "reviews")]
    Reviews,
    #[serde(rename = "watching")]
    Watching,
}

/// A stopped agent's verdict: finished, or stalled with work left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Finish {
    Finished,
    Stalled,
}

/// What the root config's decorators said of a workspace: sort values and groups by decorator id.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Decor {
    #[serde(default)]
    pub sort: BTreeMap<String, f64>,
    #[serde(default)]
    pub group: BTreeMap<String, String>,
}

/// One card of the sidebar, with the fields the list rules read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The tmux tab name: a workspace, or an orchestration tab such as `@root`.
    pub tab: String,
    pub section: Section,
    #[serde(default)]
    pub state: Option<AgentState>,
    #[serde(default)]
    pub finish: Option<Finish>,
    /// Why the card could not be read; an empty text counts as none.
    #[serde(default)]
    pub fault: Option<String>,
    /// Why the last background removal failed; an empty text counts as none.
    #[serde(default)]
    pub error: Option<String>,
    /// Why the merged-PR sweep kept the workspace.
    #[serde(default)]
    pub blocked: Option<String>,
    /// The session ended but unsaved work keeps the workspace.
    #[serde(default)]
    pub unsaved: bool,
    /// Epoch ms the agent entered its state.
    #[serde(default)]
    pub since: Option<f64>,
    #[serde(default)]
    pub card: Option<StateCard>,
    #[serde(default)]
    pub decor: Option<Decor>,
}

impl Entry {
    /// Whether the card could not be read or its removal failed.
    pub(crate) fn failed(&self) -> bool {
        self.fault.as_deref().is_some_and(|text| !text.is_empty())
            || self.error.as_deref().is_some_and(|text| !text.is_empty())
    }
}
