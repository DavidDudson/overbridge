//! What the lane and sort rules read of a sidebar card (`Entry` of `src/sidebar.ts`).

use std::collections::BTreeMap;

use ob_proto::agent::AgentState;
use ob_proto::gui::StateCard;
use serde::Deserialize;

/// The frame a card is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Section {
    #[serde(rename = "orchestration")]
    Orchestration,
    #[default]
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
    #[serde(default)]
    pub badges: Vec<Badge>,
}

/// One decorator badge: its text and the colour it is drawn in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Badge {
    pub text: String,
    #[serde(default)]
    pub color: Option<String>,
}

/// One cell of the progress bar: its glyph and the name of its colour.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BarCell {
    pub glyph: String,
    pub color: String,
}

/// Where a workspace is in its lifecycle, as the card draws it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Progress {
    /// The stage the bar is at, such as `check-fix`.
    pub current: String,
    #[serde(default)]
    pub mergeable: bool,
    #[serde(default)]
    pub bar: Vec<BarCell>,
}

/// The yes-or-no facts that flag a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marks {
    /// The session ended, but unsaved work keeps the workspace.
    #[serde(default)]
    pub unsaved: bool,
    /// Its class rose, but processes started before keep their nice until they restart.
    #[serde(default)]
    pub priority_stuck: bool,
    /// The machine-pressure loop stopped one of its build trees.
    #[serde(default)]
    pub asleep: bool,
}

/// One card of the sidebar, with the fields the list rules and the status line read.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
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
    /// Epoch ms the agent entered its state.
    #[serde(default)]
    pub since: Option<f64>,
    #[serde(default)]
    pub card: Option<StateCard>,
    #[serde(default)]
    pub decor: Option<Decor>,
    /// The agent state's glyph.
    #[serde(default)]
    pub glyph: String,
    /// The work item and title when known, else the workspace name.
    #[serde(default)]
    pub label: String,
    /// The agent's live cleanup recommendation.
    #[serde(default)]
    pub cleanup: Option<String>,
    #[serde(default)]
    pub local_review: Option<String>,
    /// Its draft PRs have sat idle: a suggestion to icebox it.
    #[serde(default)]
    pub idle_hint: Option<String>,
    #[serde(flatten)]
    pub marks: Marks,
    /// Where the work is in its lifecycle, the text after the bar.
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub progress: Option<Progress>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub agents: u32,
    /// What the turn is after, which replaces the stage section on the status line.
    #[serde(default)]
    pub goal: Option<String>,
    /// The tool call running now, and when it began.
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub action_since: Option<f64>,
    #[serde(default)]
    pub proposals: u32,
    /// The agent is running a command that is not a check.
    #[serde(default)]
    pub tooling: bool,
}

impl Entry {
    /// Whether the card could not be read or its removal failed.
    pub(crate) fn failed(&self) -> bool {
        self.fault.as_deref().is_some_and(|text| !text.is_empty())
            || self.error.as_deref().is_some_and(|text| !text.is_empty())
    }
}
