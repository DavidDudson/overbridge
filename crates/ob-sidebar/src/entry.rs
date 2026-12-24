//! What the lane and sort rules read of a sidebar card (`Entry` of `src/sidebar.ts`).

use std::collections::BTreeMap;

use ob_proto::agent::AgentState;
use ob_proto::gui::StateCard;

use crate::look::{Receipt, TabBadge};
use ob_state::Gauge;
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
    /// What the stage asks of the workspace, in a few words.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub mergeable: bool,
    #[serde(default)]
    pub bar: Vec<BarCell>,
    /// One state per stage in lifecycle order, as the card sent them; set by `progress_of_card`, never read from an entry's JSON.
    #[serde(skip_deserializing)]
    pub cells: Vec<String>,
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

/// How many of a workspace's checks run and wait in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Checks {
    pub running: u64,
    pub waiting: u64,
    /// The heavy ones among `running`.
    #[serde(default)]
    pub heavy_running: u64,
    /// The heavy ones among `waiting`.
    #[serde(default)]
    pub heavy_waiting: u64,
}

/// One stack of PRs a workspace claims, bottom first, with the claimed one and the group each layer has reached.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Stack {
    pub prs: Vec<u64>,
    pub current: u64,
    #[serde(default)]
    pub reached: BTreeMap<String, String>,
}

/// A claimed PR and its state.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PrRef {
    pub number: u64,
    pub status: String,
}

/// The Orchestrator's counters: workspaces watched, workspaces that want you, and what they ask.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub watching: u64,
    pub needs_you: u64,
    #[serde(default)]
    pub kinds: Vec<(String, u64)>,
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
    /// An admin workspace: decorators never see it, and it ends only when the user removes it.
    #[serde(default)]
    pub admin: bool,
    /// The workspace's task counts, ready to draw.
    #[serde(default)]
    pub tasks: Option<String>,
    /// A note from the workspace's local review, for the task line.
    #[serde(default)]
    pub local_note: Option<String>,
    /// The agent state's glyph.
    #[serde(default)]
    pub glyph: String,
    /// The work item and title when known, else the workspace name.
    #[serde(default)]
    pub label: String,
    /// How many cards of this one's group a fold left out; the group header shows it.
    #[serde(skip)]
    pub folded: usize,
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
    /// How many of its checks run and wait in the queue.
    #[serde(default)]
    pub checks: Option<Checks>,
    /// The work item id alone, which a compact card shows in place of the label.
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub stacks: Vec<Stack>,
    #[serde(default)]
    pub prs: Vec<PrRef>,
    /// A PR-listing tab: how many it lists and an icon per PR.
    #[serde(default)]
    pub badge: Option<TabBadge>,
    /// The last finished turn, on the selected card only.
    #[serde(default)]
    pub receipt: Option<Receipt>,
    /// Context window use, on a busy card.
    #[serde(default)]
    pub gauge: Option<Gauge>,
    /// A workspace's check queue class icon.
    #[serde(default)]
    pub priority_icon: Option<String>,
    /// Its top cache is older than the limit: the card is dimmed.
    #[serde(default)]
    pub stale: bool,
    /// On the Orchestrator's card: how many workspaces are watched and how many want you.
    #[serde(default)]
    pub counts: Option<Counts>,
    /// The clock `animate` stamped on a card that moves; unset draws it still.
    #[serde(default)]
    pub at: Option<f64>,
    /// The heading this card sits under while the sidebar groups by a decorator.
    #[serde(default)]
    pub group: Option<String>,
}

impl Entry {
    /// Whether the card could not be read or its removal failed.
    pub(crate) fn failed(&self) -> bool {
        self.fault.as_deref().is_some_and(|text| !text.is_empty())
            || self.error.as_deref().is_some_and(|text| !text.is_empty())
    }
}
