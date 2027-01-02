//! The GUI contract: the view models the server publishes and the events that say one changed.
//!
//! Source of `proto/schemas/gui-*.schema.json`, held to `proto/fixtures/gui`. A reader ignores unknown
//! fields, so adding one with `#[serde(default)]` keeps `SCHEMA_VERSION`; renaming, removing or
//! retyping one bumps it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agent::TurnSummary;

mod artifacts;
mod automation;
pub mod check_queue;
pub mod checks;
mod decider;
mod figure;
mod hide;
mod hunk;
mod item_status;
pub mod perf;
mod releases;
mod scope;
mod settings;
mod severity;
mod ticket;
pub mod ws_checks;

pub use artifacts::{
    ArtifactCategory, ArtifactKind, ArtifactLine, ArtifactProblem, ArtifactRow, Artifacts,
    artifact_lines,
};
pub use automation::{Automation, AutomationOutcome, AutomationRow};
pub use decider::{ArchivedDecider, Decider, DeciderResolver};
pub use figure::Figure;
pub use hide::{ArchivedHideReason, HideReason, HideReasonResolver};
pub use hunk::{HunkIndex, Inseparable, Side, files_of, patch_path, within};
pub use item_status::{ArchivedItemStatus, ItemStatus, ItemStatusResolver};
pub use releases::{Release, Releases};
pub use scope::Scope;
pub use settings::{
    ButtonList, ButtonPlace, ConfigButton, ConfigButtonKind, ConfigSetting, ConfigSettings,
    ConfigSource, ModRow, RegisteredRepo, RepoConfig, RepoOnGithub,
};
pub use severity::{ArchivedFindingSeverity, FindingSeverity, FindingSeverityResolver};
pub use ticket::{TicketComment, TicketDoc, TicketField, TicketLink};

wire_enum! {
    AgentState from crate::agent::AgentState {
        Empty => "empty",
        Idle => "idle",
        Busy => "busy",
        Done => "done",
        Bg => "bg",
        Waiting => "waiting",
        Login => "login",
        End => "end",
    }
}

wire_enum! {
    EnvStatus from crate::state::EnvStatus {
        Queued => "queued",
        Preparing => "preparing",
        Ready => "ready",
        Approved => "approved",
        Posted => "posted",
    }
}

wire_enum! {
    TaskKind from crate::state::TaskKind {
        Impl => "impl",
        Commit => "commit",
        Ack => "ack",
        Ci => "ci",
        Conflict => "conflict",
        Ac => "ac",
    }
}

wire_enum! {
    TaskResult from crate::state::TaskResult {
        Done => "done",
        Obsolete => "obsolete",
        Skipped => "skipped",
        Blocked => "blocked",
        Failed => "failed",
    }
}

wire_enum! {
    /// A PR's classified state.
    PrStatus {
        Merged => "merged",
        Mergeable => "mergeable",
        Failing => "failing",
        Conflict => "conflict",
        Pending => "pending",
        Blocked => "blocked",
        Closed => "closed",
    }
}

wire_enum! {
    /// Where a work item stands.
    WorkStatus {
        Todo => "todo",
        InProgress => "in-progress",
        Blocked => "blocked",
        Done => "done",
    }
}

wire_enum! {
    /// A work item's place in the initiative, epic, task, subtask hierarchy.
    WorkLevel {
        Initiative => "initiative",
        Epic => "epic",
        Task => "task",
        Subtask => "subtask",
    }
}

wire_enum! {
    /// What a work row was joined with.
    WorkLinkKind {
        Issue => "issue",
        Pr => "pr",
    }
}

/// A GitHub issue or PR that is the same ticket as a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkLink {
    pub kind: WorkLinkKind,
    pub id: String,
    pub url: String,
}

/// A "blocked by" link read from a description and confirmed by nobody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkGuess {
    /// The key of the row guessed to block.
    pub id: String,
    /// The words of the description the guess rests on.
    pub quote: String,
}

wire_enum! {
    /// A request's state, as the requests inbox sees it.
    RequestStatus {
        Pending => "pending",
        Running => "running",
        Done => "done",
        Failed => "failed",
        Denied => "denied",
        Expired => "expired",
        Refused => "refused",
        Manual => "manual",
    }
}

/// The version of every model and event in this module.
pub const SCHEMA_VERSION: u32 = 2;

/// What a GUI built for `SCHEMA_VERSION` makes of a server's version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compat {
    /// Same version: read every model.
    Match,
    /// The server is newer: say so, keep the last model.
    ServerNewer,
    /// The server is older: say so, keep the last model.
    ServerOlder,
}

/// Compares the `schemaVersion` of a server's first event with this build's.
#[must_use]
pub fn compat(server: u32) -> Compat {
    match server.cmp(&SCHEMA_VERSION) {
        std::cmp::Ordering::Equal => Compat::Match,
        std::cmp::Ordering::Greater => Compat::ServerNewer,
        std::cmp::Ordering::Less => Compat::ServerOlder,
    }
}

/// The data of the first SSE event (`event: hello`) on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub schema_version: u32,
}

/// The data of an `event: changed` frame: the view `key` to read again.
///
/// Keys are `sidebar`, `worklist`,
/// `prlist:prs`, `prlist:reviews`, `perf`, `requests`, `review`, `held:<ws>`, `top:<ws>`, `turns:<ws>` and `agent:<ws>`.
/// `seq` is the change's sequence number, also the frame's SSE `id`; absent from a daemon that predates it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Changed {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

/// What the noise analysis says about one repo's diff, sent with its text.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
#[serde(rename_all = "camelCase")]
pub struct DiffNotes {
    /// The files of the diff, in the order of its text.
    pub files: Vec<FileNote>,
    pub counts: DiffCounts,
    /// The repo's `diff.context`: lines kept around a change in the focused view.
    #[serde(default = "default_context")]
    pub context: u32,
    /// The repo's `diff.relaxed-context`: the same once the context is relaxed.
    #[serde(default = "default_relaxed_context")]
    pub relaxed_context: u32,
}

/// The `diff.context` default, for a daemon that sends no context.
const fn default_context() -> u32 {
    1
}

const fn default_relaxed_context() -> u32 {
    3
}

/// One file of a diff.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
#[serde(rename_all = "camelCase")]
pub struct FileNote {
    /// The new path.
    pub path: String,
    /// Nothing in it is left to read.
    pub hidden: bool,
    /// Set when the whole file is noise. A hidden file without one has a reason on every block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<HideReason>,
    /// On a `repeated` file: the file that shows the same change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
    /// The file's hunks, in the order of the text.
    pub hunks: Vec<HunkNote>,
    /// What the file's items did; empty when there is no item list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ItemNote>,
    /// The new side's text and items, for a view that shows changed items whole; absent for a file without them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceNote>,
    /// The new side's lines, for syntax colours, where `source` does not carry them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<String>,
}

/// The new side of one file.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct SourceNote {
    pub lines: Vec<String>,
    /// Its functions and types, in source order.
    pub items: Vec<ItemSpan>,
}

/// Where one function or type sits; every line is 1-based.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct ItemSpan {
    pub start: u32,
    /// The line that names it.
    pub header: u32,
    pub end: u32,
    /// It only holds other items, such as an impl or a class, so it is never shown whole.
    #[serde(default)]
    pub container: bool,
}

/// One entry of a file's item list.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
#[serde(rename_all = "camelCase")]
pub struct ItemNote {
    pub status: ItemStatus,
    /// The name, led by what holds it; the old one for a removal.
    pub name: String,
    /// The old name of a rename, or where a move came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The signature changed, not only the body.
    #[serde(default)]
    pub signature: bool,
    /// The two sides were matched by similarity, so they may be unrelated.
    #[serde(default)]
    pub guess: bool,
    /// The item's first line: in the old file for a removal, else in the new one.
    pub start: u32,
    /// Its last line.
    pub end: u32,
}

/// One hunk of a file.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct HunkNote {
    /// One per change block: each run of added and removed lines between context lines, in order.
    pub blocks: Vec<BlockNote>,
    /// The function or type holding its first changed line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// One change block.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct BlockNote {
    /// Why it is hidden; absent when it is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<HideReason>,
    /// A short detail of the reason, such as `count→total`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Names the block by its file, item and changed lines, so a verdict on it goes stale when any of them changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Whether it matters and who said so; absent while nothing has judged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judged: Option<Judged>,
}

/// The folder under `<meta>` with each workspace's stored verdicts, `<ws>.json`: block key to [`Judged`].
pub const VERDICTS_DIR: &str = "diff-verdicts";

/// The verdict on one change block.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct Judged {
    /// False only when an agent judged it routine.
    pub matters: bool,
    /// The rule id, such as `new-item` or `security`.
    pub rule: String,
    pub by: Decider,
    pub why: String,
}

/// How much of a repo's diff there is, and how much is left to read.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
#[serde(rename_all = "camelCase")]
pub struct DiffCounts {
    pub files: u64,
    pub files_to_read: u64,
    /// Added plus removed lines.
    pub lines: u64,
    pub lines_to_read: u64,
    /// What hid the rest, per reason.
    pub hidden: Vec<HiddenCount>,
}

/// What one reason hid.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct HiddenCount {
    pub reason: HideReason,
    /// Files hidden whole.
    pub files: u64,
    /// Change blocks hidden inside other files.
    pub blocks: u64,
    pub lines: u64,
}

/// The data of an `event: snapshot` frame: where the stream stands.
///
/// Sent first to a client with nothing to resume from, and after a `resync`: the
/// newest `seq` and the `seq` each key last changed at. A client reads again every view whose key it holds at an older seq.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Snapshot {
    pub seq: u64,
    pub keys: BTreeMap<String, u64>,
}

/// The data of an `event: resync` frame: the client's view of the stream has a gap.
///
/// It missed changes the daemon no longer holds (or was dropped for being
/// slow, or met a daemon that restarted), so what it holds is suspect; a `snapshot` follows at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Resync {
    pub seq: u64,
}

/// One repo a workspace has claimed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoClaim {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    /// Every PR of the claim's stack, bottom first; empty when unstacked or the top cache does not know.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<u64>,
    /// The PR's check rollup, such as `success` or `failure`; absent when the PR list does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    /// The names of the failing checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<String>,
    /// How far the PR's checks are; absent when the PR list does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<ClaimJobs>,
    /// The PR's checks as the workspace's top cache last read them; empty when it holds none.
    #[serde(default, rename = "jobList", skip_serializing_if = "Vec::is_empty")]
    pub job_list: Vec<TopJob>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClaimJobs {
    /// Passed, failed and skipped.
    pub done: u64,
    pub total: u64,
    pub running: u64,
    /// The check list was cut short, so the counts are partial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// One drawn item of a workspace's state card: its headline or a chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateLine {
    /// The item key, such as `pending.plan`; stable, so a pane can style by it.
    pub key: String,
    /// `pending`, `failure`, `running`, `waiting` or `rest`.
    pub class: String,
    /// The glyph's name in the pane icon table (a Nerd Font glyph, never an emoji).
    pub glyph: String,
    /// The colour's name.
    pub color: String,
    pub text: String,
}

/// One kind of thing waiting on the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct StatePending {
    /// `permission`, `question`, `plan-approval`, `request`, `comment-approval`, `review-to-read` or `stuck-failure`.
    pub kind: String,
    pub count: u32,
    /// Epoch ms the first of them appeared.
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One drawn cell of the progress bar, or the separator between two groups of stages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateBarCell {
    pub glyph: String,
    /// The colour's name.
    pub color: String,
}

/// Where the workspace is in its lifecycle: sixteen stages, each in one state, and the one line that says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateProgress {
    /// One state per stage, in lifecycle order: `pending`, `running`, `failed`, `done`, `clean`, `skipped` or `n/a`.
    pub cells: Vec<String>,
    /// The stage the bar is at: `plan`, `implement`, `check`, `check-fix`, `mob-review`, `review-fix`, `pr`, `ci`, `ci-fix`,
    /// `ai-review`, `ai-fix`, `human-review`, `human-fix`, `sync-main`, `mergeable` or `merged`.
    pub current: String,
    /// Every stage before mergeable is settled and the PR is not merged yet.
    pub mergeable: bool,
    /// The PR was closed without merging.
    pub closed: bool,
    /// The stage and one detail, such as `check fixes · lint`.
    pub text: String,
    /// The bar drawn as cells, with a separator between groups.
    pub bar: Vec<StateBarCell>,
    /// The work's own step list; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<StateSteps>,
}

wire_enum! {
    /// Where one step of the work is.
    StepStatus {
        Pending => "pending",
        Running => "running",
        Done => "done",
        Failed => "failed",
        Skipped => "skipped",
        NotNeeded => "not-needed",
    }
}

/// One step of the work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateStep {
    pub key: String,
    pub label: String,
    pub state: StepStatus,
    /// Why it is skipped, not needed or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The local checks recorded for the checks step, the failing ones first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<StepCheck>,
}

/// A local check command and its last outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StepCheck {
    pub command: String,
    pub passed: bool,
    /// Refused as too broad, so nothing ran; `passed` is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

/// The steps this kind of work owes and how far along it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateSteps {
    /// Such as `6 of 11 · checks`.
    pub headline: String,
    /// Steps done or skipped.
    pub done: u32,
    /// Steps that apply.
    pub total: u32,
    /// The key of the step the work is at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// Every step in order, those not needed included.
    pub list: Vec<StateStep>,
}

/// The removed workspaces that left a record, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Finished {
    pub rows: Vec<FinishedRow>,
}

/// One removed workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedRow {
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// How it ended, in one line.
    pub ended: String,
    /// When it ended, else when its record last changed, epoch ms.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    /// Its ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// Its PR titles and follow-ups, which a search reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
    /// Absent when the release read names none of its pull requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<FinishedRelease>,
}

/// CI and token cost with their total, and CI and agent time with theirs. The CI cost is a list-price estimate. An absent
/// part was not recorded; a partial total left something out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts about two sums, each its own wire field"
)]
pub struct CostTotals {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci_usd: Option<Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_usd: Option<Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci_ms: Option<Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_ms: Option<Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<Figure>,
    pub cost_partial: bool,
    pub time_partial: bool,
    /// Some CI job ran on a runner with no price.
    pub ci_unpriced: bool,
    /// Some turn used a model with no price.
    pub token_unpriced: bool,
}

/// One workspace's totals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkspaceCost {
    pub ws: String,
    pub cost: CostTotals,
}

/// The totals of some workspaces, the dearest first, and their sum.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CostBreakdown {
    pub total: CostTotals,
    pub rows: Vec<WorkspaceCost>,
}

/// What a removed workspace left of itself; an absent fact was not recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, rename_all = "camelCase")]
pub struct FinishedFacts {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// `merged` or `closed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    /// Who merged or closed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Lines over every PR; absent when any PR's count is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_pct: Option<u64>,
    /// The PRs' CI checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks_passed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks_failed: Option<u64>,
    /// The agent's note of what shipped, a paragraph a layer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shipped: Option<String>,
    /// The tickets left for later; absent when none were recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_ups: Option<Vec<String>>,
    /// Answered questions, decided review findings and decided proposals, oldest first and the undated last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<FinishedDecision>,
    /// Follow-up tickets, then findings still open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<FinishedLeft>,
}

/// One thing decided while a finished workspace worked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedDecision {
    pub what: String,
    /// `you` or `agent`; absent when not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    /// Epoch ms; absent when not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

/// One thing left for later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedLeft {
    /// The follow-up ticket; absent for an open finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The ticket's title or the finding; absent when a ticket's title is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One finished workspace with what became of every step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedSummary {
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub ended: String,
    pub at: u64,
    #[serde(default)]
    pub facts: FinishedFacts,
    /// Absent when neither history nor the CI ledger holds anything of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostTotals>,
    pub steps: Vec<FinishedStep>,
    /// Whether it can be started again; absent from a server that cannot say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<FinishedRestart>,
    /// Absent when the release read names none of its pull requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<FinishedRelease>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedRestart {
    /// Why it cannot be; absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// A local check of a finished workspace and how it last ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedCheck {
    /// Set when the work had several layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub command: String,
    pub passed: bool,
    /// The outcome in words, such as `passed, 3 run(s)`.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedStep {
    pub key: String,
    pub label: String,
    /// Absent when the step's state was not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StepStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The step's outcome, templated from the record; empty when it has nothing to add.
    pub body: String,
    /// Retained screenshots, as absolute paths.
    pub images: Vec<String>,
    pub links: Vec<FinishedLink>,
    /// The checks step's local checks, layer by layer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<FinishedCheck>,
}

/// Something shown elsewhere: a published artifact, a pull request or a retained file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedLink {
    pub label: String,
    /// A web URL, or an absolute path.
    pub target: String,
}

/// What a card says of a workspace: the one headline, the other active regions as chips, and what waits on the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateCard {
    pub headline: StateLine,
    pub chips: Vec<StateLine>,
    pub pending: Vec<StatePending>,
    /// The workspace's progress bar; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<StateProgress>,
    /// The longest-running local check, else the longest-queued one; absent with neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<StateCheck>,
    /// Failing checks, open review findings and threads, and merge conflicts; zero is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problems: Option<u64>,
}

wire_enum! {
    CheckKind {
        Lint => "lint",
        Types => "types",
        Format => "format",
        Test => "test",
        Build => "build",
        Budget => "budget",
        Deps => "deps",
        Visual => "visual",
        Docs => "docs",
        Codegen => "codegen",
        Git => "git",
        Other => "other",
    }
}

/// A workspace's running or queued local check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateCheck {
    pub kind: CheckKind,
    /// False while it waits in the queue.
    pub running: bool,
}

/// The check-queue class of a workspace's claims.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Priority {
    pub name: String,
    /// A Nerd Font glyph.
    pub icon: String,
}

/// How full the agent's context window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContextUse {
    /// 0 through 100.
    pub pct: u64,
    /// It was compacted not long ago.
    pub compacted: bool,
}

/// How many tasks of a workspace are in each state. Counts only, so it is safe to store and show anywhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskCounts {
    pub left: u64,
    pub blocked: u64,
    pub acs_met: u64,
    pub acs_skipped: u64,
    pub acs_open: u64,
}

/// A commit range's `from` that means where its `to` left the default branch.
pub const COMMITS_FROM_DEFAULT: &str = "default";

/// How many review findings of a workspace are undecided or decided.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FeedbackCounts {
    pub open: u64,
    pub settled: u64,
}

wire_enum! {
    FeedbackState {
        Open => "open",
        NeedsHuman => "needs-human",
        Fixed => "fixed",
        Skipped => "skipped",
    }
}

wire_enum! {
    FeedbackCategory {
        Bug => "bug",
        Security => "security",
        Design => "design",
        Test => "test",
        Docs => "docs",
        Style => "style",
        Question => "question",
        Other => "other",
    }
}

wire_enum! {
    FeedbackRecommend {
        Fix => "fix",
        Reply => "reply",
        Decline => "decline",
        Ask => "ask",
    }
}

/// One review finding: a panel's, a bot's or a person's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FeedbackItem {
    pub id: String,
    pub source: String,
    pub reviewer: String,
    pub severity: String,
    pub file: String,
    /// Zero for a finding about no line.
    pub line: u64,
    pub summary: String,
    /// The reviewer's full text: the problem and what to do about it.
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<FeedbackCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommend: Option<FeedbackRecommend>,
    /// The repo folder; absent when none is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The commit it was found in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub state: FeedbackState,
    /// The commit that fixed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// The reason code of a dismissed finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Who decided it, such as `agent`, `user`, `aggregate`, `review-outcome` or `review-inferred`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The line saying why or how.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `as-suggested` or `different`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
}

/// `GET /view/feedback/<ws>`: every review finding, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Feedback {
    pub ws: String,
    pub items: Vec<FeedbackItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RowAgent {
    pub state: AgentState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<Vec<u64>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RowTurn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted_at: Option<u64>,
}

impl From<TurnSummary> for RowTurn {
    fn from(stored: TurnSummary) -> Self {
        let TurnSummary {
            started_at,
            ended_at,
            edits,
            errors,
            compacted_at,
            extra: _unserved,
        } = stored;
        Self {
            started_at,
            ended_at,
            edits,
            errors,
            compacted_at,
        }
    }
}

/// One workspace card of the sidebar.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, each a wire field"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SidebarRow {
    pub ws: String,
    pub agent: RowAgent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<RowTurn>,
    pub repos: Vec<RepoClaim>,
    pub iceboxed: bool,
    pub blocked: bool,
    /// A review environment, listed apart from the groups.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
    /// An admin workspace.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    /// The workspace's state machine card; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StateCard>,
    /// The sidebar group's key (`comment-proposals`, `burning-tokens`, ...); absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Epoch ms the workspace began waiting on the user, or its headline began; the order inside a group.
    #[serde(
        default,
        rename = "waitingSince",
        skip_serializing_if = "Option::is_none"
    )]
    pub waiting_since: Option<u64>,
    /// The armada the workspace is an item of; absent outside one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armada: Option<RowArmada>,
    /// The work item's title with no id or conventional prefix; absent when none is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The work item's id, such as `#12` or `ENG-12`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// Where the work item opens in a browser.
    #[serde(default, rename = "itemUrl", skip_serializing_if = "Option::is_none")]
    pub item_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    /// Absent without a fresh reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUse>,
    /// The workspace's task counts; absent with no task list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<TaskCounts>,
    /// Tasks resolved done, acceptance criteria aside; absent with no task list.
    #[serde(default, rename = "tasksDone", skip_serializing_if = "Option::is_none")]
    pub tasks_done: Option<u64>,
    /// Panel findings; absent with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<FeedbackCounts>,
    /// Why the last removal failed, until the next one begins.
    #[serde(
        default,
        rename = "removeError",
        skip_serializing_if = "Option::is_none"
    )]
    pub remove_error: Option<String>,
    /// Inbox events nobody has read; zero is left out.
    #[serde(
        default,
        rename = "inboxUnread",
        skip_serializing_if = "Option::is_none"
    )]
    pub inbox_unread: Option<u64>,
    /// Unread events delivery gave up on; zero is left out.
    #[serde(
        default,
        rename = "inboxStuck",
        skip_serializing_if = "Option::is_none"
    )]
    pub inbox_stuck: Option<u64>,
    /// What the root config's decorators last said of it; absent when none gave a sort or a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decor: Option<RowDecor>,
    /// Why it is frozen, paused or stopped; absent when it is none of those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    /// Whole days a draft-only workspace has been idle, once past `icebox.idle-days`.
    #[serde(default, rename = "idleDays", skip_serializing_if = "Option::is_none")]
    pub idle_days: Option<u64>,
}

wire_enum! {
    HoldReason {
        Frozen => "frozen",
        Blocked => "blocked",
        Paused => "paused",
        LocalReview => "local review",
        CheckWait => "check-wait",
        InboxWait => "inbox-wait",
        ArmadaPaused => "armada-paused",
        // the machine-pressure loop stopped its processes; it is not iceboxed
        Asleep => "asleep",
        // its waits can never be met; it keeps its tab
        Stranded => "stranded",
    }
}

wire_enum! {
    HoldStanding {
        Paused => "paused",
        Iceboxed => "iceboxed",
        LocalReview => "local-review",
    }
}

/// Why a workspace is held and what it waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Hold {
    pub reason: HoldReason,
    /// Whether it resumes by itself; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<HoldStanding>,
    /// Why its trigger can no longer fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// The PR a block waits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<HoldPr>,
    /// The workspace a block waits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The armada whose item a block waits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armada: Option<String>,
    /// The armada item it waits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_url: Option<String>,
    /// The blocker was removed, lost or closed without merging.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// The queued or running checks, by program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// What the machine has to drop before the pressure loop resumes it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machine: Vec<HoldReading>,
}

/// A PR named by `owner/name` and number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct HoldPr {
    pub slug: String,
    pub number: u64,
}

wire_enum! {
    HoldMeter {
        Cpu => "cpu",
        Memory => "memory",
    }
}

/// One machine reading in percent, and the percent it has to be under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct HoldReading {
    pub meter: HoldMeter,
    pub pct: u64,
    pub under: u64,
}

/// One workspace's decorator sort values and groups, each by decorator id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RowDecor {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sort: BTreeMap<String, Figure>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group: BTreeMap<String, String>,
}

/// A configured decorator of the workspaces list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SidebarDecorator {
    pub id: String,
    /// The order its group view lists the groups in; groups it does not name follow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

/// One usage-limit window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    /// The share used, 0 through 100.
    pub pct: u64,
    /// Epoch ms the window resets.
    pub resets_at: u64,
    /// How likely the window is to run out before it resets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<LimitRisk>,
    /// The share projected at reset, which may pass 100; absent early in the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected: Option<u64>,
}

/// Claude's usage limits; a window is absent without a fresh reading of it, or once it has reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct UsageLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<LimitWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<LimitWindow>,
}

wire_enum! {
    LimitRisk {
        Low => "low",
        Medium => "medium",
        High => "high",
    }
}

wire_enum! {
    MainCiState {
        Passing => "passing",
        Failing => "failing",
        Running => "running",
    }
}

wire_enum! {
    MainCheckResult {
        Passed => "passed",
        Failed => "failed",
        Running => "running",
        Skipped => "skipped",
    }
}

/// One check on a default branch's head; times are epoch ms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct MainCheck {
    pub name: String,
    /// Absent for a commit status and a check no workflow ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    pub result: MainCheckResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The names of the same workflow's checks this one waits on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MainCi {
    pub repo: String,
    pub state: MainCiState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The commit the checks ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The head commit's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The head commit's subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    /// Epoch ms the checks were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<MainCheck>,
    /// Checks past the first page, which were not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<u64>,
    /// How the newest commits ended, the head first; empty when the history was not read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<MainCheckResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broke: Option<BreakingMerge>,
}

/// The merge a red default branch broke on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct BreakingMerge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Merges since, not counting the one that broke it.
    pub on_top: u64,
}

/// What `state.rows` changes of one sidebar group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GroupLook {
    /// The group's key, as a row's `group` names it.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A colour name, as a `StateLine` carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `GET /gui/sidebar`: every workspace the sidebar lists, in its order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Sidebar {
    pub workspaces: Vec<SidebarRow>,
    /// Absent when neither window is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<UsageLimits>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mains: Vec<MainCi>,
    /// The server's version; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    /// The configured decorators, in config order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorators: Vec<SidebarDecorator>,
    /// The groups `state.rows` renames or recolours.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupLook>,
    /// Present only while the server is still taking over the agents a previous one left running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore: Option<Restore>,
}

/// How far the server is in taking over the running agents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Restore {
    pub done: u64,
    pub total: u64,
    /// The workspace whose agent is being attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The workspaces still to attach, the current one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
}

wire_enum! {
    /// Where a launch setting comes from, strongest first.
    SettingSource {
        Workspace => "workspace",
        Config => "config",
        Role => "role",
        Default => "default",
    }
}

/// One launch setting; no value when the agent picks its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Setting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub source: SettingSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// What the workspace's agent starts on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentSettings {
    pub model: Setting,
    pub effort: Setting,
    /// A change waits for the turn in progress to end.
    #[serde(default)]
    pub pending: bool,
    /// Why the last change was undone, for the orchestrator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why a planning run started on its effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A workspace's agent file and last turn receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Agent {
    pub ws: String,
    pub agent: RowAgent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<RowTurn>,
    /// The workspace's state machine card; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StateCard>,
    /// The workspace's open browser panel; absent while none is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserCard>,
    /// Absent from a server that predates it, and for an agent that takes no model or effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<AgentSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUse>,
}

/// A workspace's running browser panel (`overbridge browser open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct BrowserCard {
    /// The repo whose `browser` config launched it.
    pub repo: String,
    pub pid: u32,
    /// Epoch ms the browser started.
    pub started_at_ms: u64,
}

/// A work item a top-panel link names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopItem {
    pub id: String,
    pub title: String,
    /// The provider's status name; empty when unknown.
    pub status: String,
}

/// Where a PR sits in its stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Layer {
    #[serde(rename = "n")]
    pub number: u32,
    pub of: u32,
}

/// An AI reviewer on a PR and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopReviewer {
    /// `Copilot` or `CodeRabbit`.
    pub name: String,
    /// `reviewing`, `reviewed`, `changes`, `comments`, `limited`, `skipped`, `failed` or `none`.
    pub state: String,
    /// The reviewer's page on the PR; absent from a cache that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A PR's checks, `CodeRabbit`'s left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopChecks {
    pub passed: u64,
    pub pending: u64,
    /// The names of the failed checks, in the order GitHub lists them.
    pub failing: Vec<String>,
    /// Every check of the head, in the order GitHub lists them; empty from a cache that predates it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<TopJob>,
}

wire_enum! {
    TopJobState {
        Queued => "queued",
        Running => "running",
        // held back by a deployment or environment gate
        Waiting => "waiting",
        Passed => "passed",
        Failed => "failed",
        Skipped => "skipped",
    }
}

/// One check of a PR's head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TopJob {
    pub name: String,
    /// The GitHub Actions workflow; absent for a check no workflow ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    pub state: TopJobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
    /// The names of the same workflow's checks this one waits on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// How long this job usually takes; only while unfinished, and once it and every unlisted job
    /// waiting on it has a usual time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_ms: Option<u64>,
    /// The usual time of the longest chain of jobs waiting on this one that GitHub has not listed
    /// yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_ms: Option<u64>,
}

/// A PR a top-panel link names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TopPr {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub draft: bool,
    /// Every PR of the stack, bottom first; empty when unstacked.
    pub stack: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_threads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<bool>,
    /// Set when the PR conflicts, also when failing checks give it another status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicting: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_pending: Option<bool>,
    /// False on a stacked PR the workspace does not claim; unset reads as claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewers: Option<Vec<TopReviewer>>,
    /// The PR's head commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The head commit CI last failed on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_failed_head: Option<String>,
    /// False when the PR has no checks at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_checks: Option<bool>,
    /// When the last check finished, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_at: Option<u64>,
    /// Unset when no check ran, and on a cache written before the summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<TopChecks>,
}

/// One link of the top panel: a PR or a work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopLink {
    pub label: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<PrStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<TopPr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<TopItem>,
}

/// A configured button and what its `status` command last printed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopButton {
    /// `<repo>/<id>`.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Absent means right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<ButtonSide>,
}

wire_enum! {
    /// Which end of the header's row a configured button takes.
    ButtonSide {
        Left => "left",
        Right => "right",
    }
}

/// `GET /gui/top/<ws>`: the top panel's lineage, PRs and buttons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Top {
    pub ws: String,
    /// When the panel's data was read, epoch ms.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The work item's id, as the sidebar card shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    pub links: Vec<TopLink>,
    pub buttons: Vec<TopButton>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The workspace's state machine card; absent from a server that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StateCard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedBlocker {
    pub id: String,
    pub title: String,
    pub url: String,
}

/// One work item of the worklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WorkRow {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<Vec<String>>,
    pub id: String,
    pub title: String,
    pub url: String,
    pub status: WorkStatus,
    /// The tracker's own name for where the item stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub labels: Vec<String>,
    pub blocked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finished_blockers: Vec<FinishedBlocker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtask_progress: Option<EpicProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_progress: Option<EpicProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<WorkLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiative_title: Option<String>,
    /// The GitHub issues and PRs joined into this row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<WorkLink>,
    /// Guessed blockers; they never change the ranking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guesses: Vec<WorkGuess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Where the row's priority class stands among the configured ones, 1 first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "type")]
    pub kind: Option<String>,
    pub updated_at: String,
    /// Who holds the item: a GitHub login or a Jira display name. Absent when no one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The item's pull request, an open one over a merged one; absent when none is linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<WorkPr>,
    /// The unfinished items waiting on this one; only served, and absent when none are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frees: Option<Frees>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decor: Option<WorkDecor>,
    /// Where the row sits in the served list; absent from the cache file and from a server that predates it.
    #[serde(flatten)]
    pub ranking: Option<Ranking>,
}

wire_enum! {
    /// Where a work item's pull request stands.
    WorkPrState {
        Open => "open",
        Draft => "draft",
        Merged => "merged",
    }
}

wire_enum! {
    /// The CI of a pull request's head, `CodeRabbit` left out.
    WorkChecks {
        Success => "success",
        Failure => "failure",
        Pending => "pending",
    }
}

wire_enum! {
    /// Where one reviewer stands.
    ReviewerState {
        Requested => "requested",
        Approved => "approved",
        Changes => "changes",
        Commented => "commented",
        // the approval was dismissed, or they were asked again after approving
        Reapprove => "reapprove",
    }
}

/// The pull request of a work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkPr {
    pub number: u64,
    pub url: String,
    pub state: WorkPrState,
    /// Absent when the head has no checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<WorkChecks>,
    /// The branch cannot be merged as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conflict: bool,
    /// People and teams; bots are left out.
    pub reviewers: Vec<WorkReviewer>,
    /// The first comment of each unresolved review thread.
    pub unresolved: Vec<WorkComment>,
}

/// One reviewer of a work item's pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkReviewer {
    pub login: String,
    pub state: ReviewerState,
    /// When they last reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// An unresolved review comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkComment {
    pub author: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// Cut to its first 300 characters.
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EpicProgress {
    pub done: usize,
    pub total: usize,
}

wire_enum! {
    BadgeColor {
        Red => "red",
        Green => "green",
        Yellow => "yellow",
        Blue => "blue",
        Purple => "purple",
        Cyan => "cyan",
        Grey => "grey",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkBadge {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<BadgeColor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkDecor {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<WorkBadge>,
}

/// How much work waits on an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Frees {
    /// Items it blocks itself.
    pub direct: usize,
    /// Items it blocks itself or through others.
    pub total: usize,
}

/// A served row's place in pick-up order, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Ranking {
    /// 1 for the ticket to pick up next.
    pub rank: usize,
    /// To do, with every blocker done.
    pub ready: bool,
    /// Rows joined by blocker or parent links share a number.
    pub stream: usize,
    /// Why the row sits where it does, the deciding one first.
    pub reasons: Vec<String>,
    /// Muted by the user, with no mention since.
    pub silenced: bool,
}

wire_enum! {
    /// Whose tickets a work list holds.
    #[derive(Hash)]
    WorklistScope {
        Assigned => "assigned",
        Unassigned => "unassigned",
        All => "all",
    }
}

/// `GET /gui/worklist`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Worklist {
    pub at: u64,
    pub rows: Vec<WorkRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub viewers: Vec<String>,
    /// Left out when the repos differ or a list names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<WorklistScope>,
    /// One line per repo or project that could not be read.
    pub notes: Vec<String>,
    /// The user's edited level mapping; left out when the built-in rules hold.
    #[serde(default, skip_serializing_if = "LevelMapping::is_empty")]
    pub levels: LevelMapping,
}

/// Which issue types and priority labels the user maps to the graph's levels, beside the built-in rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LevelMapping {
    #[serde(skip_serializing_if = "is_default")]
    pub jira: LevelNames,
    #[serde(skip_serializing_if = "is_default")]
    pub github: LevelNames,
    #[serde(skip_serializing_if = "is_default")]
    pub priority: PriorityLabels,
}

/// One tracker's issue type names per level.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LevelNames {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub initiative: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub epic: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub task: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtask: Vec<String>,
}

/// The labels read as each priority, P0 first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct PriorityLabels {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub p0: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub p1: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub p2: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub p3: Vec<String>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    value == &T::default()
}

fn names_one(names: &[String], wanted: &str) -> bool {
    names
        .iter()
        .any(|name| name.trim().to_lowercase() == wanted.trim().to_lowercase())
}

impl LevelMapping {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The most urgent priority, 0 to 3, that one of `labels` is listed under.
    #[must_use]
    pub fn priority_of(&self, labels: &[&str]) -> Option<u8> {
        let ranks = &self.priority;

        (0_u8..)
            .zip([&ranks.p0, &ranks.p1, &ranks.p2, &ranks.p3])
            .find(|(_, names)| labels.iter().any(|label| names_one(names, label)))
            .map(|(rank, _)| rank)
    }
}

impl LevelNames {
    /// The level `kind` is listed under.
    #[must_use]
    pub fn level_of(&self, kind: &str) -> Option<&'static str> {
        [
            ("initiative", &self.initiative),
            ("epic", &self.epic),
            ("task", &self.task),
            ("subtask", &self.subtask),
        ]
        .into_iter()
        .find(|(_, names)| names_one(names, kind))
        .map(|(level, _)| level)
    }
}

/// One AI reviewer on a listed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrBot {
    /// `Copilot` or `CodeRabbit`.
    pub name: String,
    /// `reviewing`, `reviewed`, `changes`, `comments`, `limited`, `skipped`, `failed` or `none`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrChange {
    pub repo: String,
    pub number: u64,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    pub listed: bool,
}

/// The review environment of a listed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrReviewEnv {
    pub ws: String,
    /// `queued`, `preparing`, `ready`, `approved` or `posted`.
    pub status: String,
    /// The PR head the agent reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// When the agent read the PR (ISO), once it held its findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Findings the post will send.
    pub kept: u64,
    /// All findings held.
    pub held: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ReviewProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Reapproval {
    pub commit: String,
    pub dismissed: bool,
}

/// One PR of a triage list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PrRow {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub draft: bool,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_threads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_threads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_requested: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    /// Each check of the head commit, for the job graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_jobs: Option<Vec<TopJob>>,
    /// The head commit has more checks than were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_cut: Option<bool>,
    /// The pending checks are all gates, so `ci` reads as passing though the PR cannot merge yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// The PR's head commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The workspace on the PR is not idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<bool>,
    /// Reviews list: `direct` when the review was asked of you, `team` when of a team of yours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Reviews list: the teams asked, `org/core, org/infra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bots: Option<Vec<PrBot>>,
    /// Present only when the row is silenced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silenced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reapproval: Option<Reapproval>,
    /// Reviews list: the review environment opened for this PR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<PrReviewEnv>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub change: Vec<PrChange>,
    /// What the `prs` decorators say of the PR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decor: Option<WorkDecor>,
}

/// `GET /gui/prs/<kind>`: `prs` (yours) or `reviews` (asked of you).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Prs {
    pub kind: String,
    pub at: u64,
    pub rows: Vec<PrRow>,
    #[serde(default, rename = "reviewEnv", skip_serializing_if = "Option::is_none")]
    pub review_env: Option<bool>,
    /// Decorator fields shown beside every row, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    /// The first decorator that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Findings and their dispositions for one key (a source, a reviewer or a category).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct StatsRow {
    pub key: String,
    pub findings: u64,
    pub actioned: u64,
    pub not_actioned: u64,
    pub pending: u64,
    /// Findings left for the user.
    #[serde(default)]
    pub left: u64,
    /// Findings the aggregate dropped as duplicates of another reviewer's.
    #[serde(default)]
    pub duplicates: u64,
    pub by_reason: BTreeMap<String, u64>,
    pub overlapping: u64,
    pub unique: u64,
    pub ignored: u64,
    pub noise: u64,
    pub decided: u64,
    pub unique_actioned: u64,
}

/// A claim with no turn for `idleDays` days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct IdleWorkspace {
    pub ws: String,
    /// Whole days since the workspace's last turn.
    pub idle_days: u64,
}

/// How often one reason was given for not actioning a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReasonCount {
    pub reason: String,
    #[serde(rename = "n")]
    pub count: u64,
}

/// Review findings statistics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FindingsStats {
    pub total: u64,
    pub cross_source: u64,
    pub sources: Vec<StatsRow>,
    pub reviewers: Vec<StatsRow>,
    pub categories: Vec<StatsRow>,
    pub reasons: Vec<ReasonCount>,
}

/// `GET /gui/stats`: the findings statistics and the idle claims. `idle_days` is the cutoff `idle` was judged by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub at: u64,
    pub idle_days: u64,
    pub idle: Vec<IdleWorkspace>,
    pub findings: FindingsStats,
}

wire_enum! {
    /// Where a declared app is.
    RunStatus {
        Stopped => "stopped",
        Starting => "starting",
        Running => "running",
        Exited => "exited",
    }
}

wire_enum! {
    LeftOver {
        Gone => "gone",
        Finished => "finished",
    }
}

wire_enum! {
    AppStarter {
        User => "user",
        Agent => "agent",
    }
}

/// How the GUI's browser pane treats a repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct AppBrowser {
    /// `browser.mode: auto`: a ready app opens the pane.
    pub auto: bool,
    /// `browser.mode: off`: there is no pane.
    pub off: bool,
    /// 0 keeps a hidden browser.
    pub idle_close_minutes: u32,
}

/// An app a checkout declares, with what its record and probes say now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct AppRow {
    /// The name to show: the workspace, or `main` for an Explore checkout.
    pub owner: String,
    /// The workspace an action on the app names.
    pub workspace: String,
    pub repo: String,
    pub id: String,
    pub label: String,
    pub status: RunStatus,
    /// False for a `when: feature-branch` app on the default branch.
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub dir: String,
    pub log: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_over: Option<LeftOver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<AppStarter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_port: Option<u16>,
}

/// A checkout whose apps cannot be read, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AppProblem {
    pub owner: String,
    pub workspace: String,
    pub repo: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct AppUsage {
    pub workspace: String,
    pub repo: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<Figure>,
    pub memory_kb: u64,
    pub up_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_pct: Option<Figure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AppsUsage {
    pub rows: Vec<AppUsage>,
}

/// One long-lived overbridge process and the build it runs; no `version` when it recorded none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Component {
    /// The workspace of an MCP server, the session of a holder; `obd` for the server.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Seconds since epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_time: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
}

/// `GET /view/components`: what is running and on which build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Components {
    pub server: Component,
    pub mcp: Vec<Component>,
    pub holders: Vec<Component>,
}

/// `GET /view/apps`: the apps of every workspace and Explore checkout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Apps {
    pub rows: Vec<AppRow>,
    pub problems: Vec<AppProblem>,
    /// The checkouts whose `browser` settings are not the defaults, with or without apps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub browsers: Vec<CheckoutBrowser>,
    /// The root's `guard.browser-mcp`: the window shares its browser with an agent.
    #[serde(
        rename = "browserDrive",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub browser_drive: bool,
}

/// One checkout's `browser` settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CheckoutBrowser {
    pub workspace: String,
    pub repo: String,
    pub browser: AppBrowser,
}

/// A file a turn changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnFile {
    pub repo: String,
    pub path: String,
    pub added: u64,
    pub deleted: u64,
}

wire_enum!(
    /// What a turn was doing, named as the turns pane draws it.
    TurnCategory {
        Planning => "planning",
        Exploring => "exploring",
        Implementing => "implementing",
        Validating => "validating",
        Reviewing => "reviewing",
        Feedback => "feedback",
        SyncingMain => "syncing main",
        FixingCi => "fixing CI",
        Shipping => "shipping",
        Delegating => "delegating",
        Waiting => "waiting",
        Other => "other",
    }
);

/// How many times a turn called one tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolCalls {
    pub tool: String,
    pub calls: u64,
}

/// The `overbridge check` runs of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnChecks {
    pub run: u64,
    pub failed: u64,
}

/// One category's share of the served turns. `tokens` is context plus output of the turns with a usage record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CategoryTotal {
    pub category: TurnCategory,
    pub turns: u64,
    pub ms: u64,
    pub tokens: u64,
    pub output: u64,
}

/// One turn of a workspace's ring. The prompt is its first line only, as the ring keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub files: Vec<TurnFile>,
    /// The latest turn, which has not stopped.
    #[serde(default)]
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<TurnCategory>,
    /// Most used first.
    #[serde(default)]
    pub tools: Vec<ToolCalls>,
    /// Unset when the turn ran no check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<TurnChecks>,
    /// Tokens the turn added to the context; negative after a compaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_added: Option<i64>,
    /// The context size the turn ended on, in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_after: Option<u64>,
}

/// `GET /view/finished-turns/<ws>`: a finished workspace's turns, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedTurns {
    pub ws: String,
    pub turns: Vec<FinishedTurn>,
}

/// One turn of a finished workspace. An absent figure was not recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FinishedTurn {
    /// The turn's start, which names it.
    pub at: u64,
    pub ended_at: u64,
    /// The first line the person typed, redacted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_added: Option<i64>,
    /// Most used first.
    #[serde(default)]
    pub tools: Vec<ToolCalls>,
    /// Unset when the turn ran no check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<TurnChecks>,
    /// Absent for a turn whose changes are no longer kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<TurnFile>>,
    /// The first line of the agent's last message, while the conversation holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<String>,
    /// Whether the conversation still holds the turn's text.
    #[serde(default)]
    pub readable: bool,
}

/// `GET /view/finished-turn/<ws>/<at>`: one turn as the conversation holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedTurnText {
    pub ws: String,
    pub at: u64,
    /// Empty once the conversation is gone.
    #[serde(default)]
    pub lines: Vec<String>,
}

/// A task still to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskLeft {
    pub id: u64,
    pub title: String,
    pub kind: TaskKind,
    pub started: bool,
    pub failed: bool,
    /// The dependencies not yet met.
    pub waiting_on: Vec<u64>,
}

/// A task that needs outside help, or an acceptance criterion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TaskNoted {
    pub id: u64,
    pub title: String,
    pub kind: TaskKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One task of the whole list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub id: u64,
    pub title: String,
    pub kind: TaskKind,
    /// The last resolution, absent if none. A failed task is still open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// The resolution's note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What raised it, such as `ci:owner/repo#12`; none for a task the agent added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// An inbox message the person did not send opened it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automated: bool,
}

impl From<&crate::state::Task> for TaskRow {
    fn from(stored: &crate::state::Task) -> Self {
        let crate::state::Task {
            id,
            title,
            kind,
            started_at,
            resolution,
            source,
            automated,
            ..
        } = stored;

        Self {
            source: source.clone(),
            automated: *automated,
            id: *id,
            title: title.clone(),
            kind: kind.into(),
            result: resolution.as_ref().map(|ended| (&ended.result).into()),
            started_at: started_at.clone(),
            note: resolution.as_ref().and_then(|ended| ended.note.clone()),
        }
    }
}

/// The `ac` tasks by state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TaskAcs {
    pub met: Vec<TaskNoted>,
    pub skipped: Vec<TaskNoted>,
    pub open: Vec<TaskNoted>,
}

/// `GET /view/tasks/<ws>` and `task status`: what a workspace still has to do. `left` and `blocked` exclude `ac` tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TaskStatus {
    pub ws: String,
    pub left: Vec<TaskLeft>,
    pub blocked: Vec<TaskNoted>,
    pub acs: TaskAcs,
    /// Every task in list order. Only the view fills it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all: Vec<TaskRow>,
}

/// `GET /view/inbox/<ws>`: the workspace's events, unread first, newest first in each. Reading it marks nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Inbox {
    pub ws: String,
    pub events: Vec<InboxRow>,
    /// How many of the events have been read.
    #[serde(default)]
    pub handled: u64,
}

wire_enum! {
    InboxSender {
        Watch => "watch",
        CheckQueue => "check-queue",
        Orchestrator => "orchestrator",
        You => "you",
        Agent => "agent",
    }
}

wire_enum! {
    InboxRoute {
        ToolCall => "tool-call",
        TurnEnd => "turn-end",
        Prompt => "prompt",
        Wait => "wait",
        Wake => "wake",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct InboxRow {
    pub category: String,
    pub summary: String,
    pub age_secs: u64,
    pub read: bool,
    /// Delivery gave up on it and nobody has read it.
    pub stuck: bool,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub at_ms: u64,
    #[serde(default)]
    pub body: String,
    /// The file holding the whole of a long message or a check's output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_path: Option<String>,
    /// Absent on an event an earlier release added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<InboxSender>,
    /// How it reached the agent, once read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<InboxRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at_ms: Option<u64>,
    /// When the agent acknowledged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acked_at_ms: Option<u64>,
    /// Replaced, or its cause gone, so it no longer awaits an acknowledgement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
    /// The start of the turn that handled it, where one was running or claimed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_at: Option<u64>,
    /// Why its sender sent it, where it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// `GET /gui/turns/<ws>`: the turns, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Turns {
    pub ws: String,
    /// The agent's context window in tokens, absent when no reading gives it.
    #[serde(
        rename = "contextWindow",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub context_window: Option<u64>,
    pub turns: Vec<Turn>,
    /// Longest time first; categories with no turn are left out.
    #[serde(default)]
    pub categories: Vec<CategoryTotal>,
}

/// One request waiting on the user. `why` is the agent's own text, never trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RequestRow {
    pub id: String,
    pub ws: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub why: String,
    pub tainted: bool,
    pub taint: Vec<String>,
    pub created_at: u64,
    pub expires_at: u64,
    /// How long an approved command may run. Absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    pub status: RequestStatus,
    /// Decisions name the digest they were read against.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<RequestShown>,
    /// Set on a `prompt` row: a message-stream agent asks, and the answer goes to its session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PromptRef {
    pub request: String,
    /// The command as shown, only when it holds nothing escaped, so it can be edited and run exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The plan an `ExitPlanMode` prompt asks to leave plan mode with, as its document reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RequestShown {
    pub heading: String,
    pub argv: Vec<String>,
    pub line: String,
    pub cwd: String,
    pub ws: String,
    pub origin: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaches: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<RequestScript>,
    /// The text of an ask hook that raised the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// Long input shown under the card, which need not be in view to approve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
    /// Set on a command handed to the user to run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed: Option<RequestHanded>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RequestHanded {
    #[serde(rename = "whyYou")]
    pub why_you: String,
    /// What the command has printed so far, its last lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<String>,
    /// The first web address the command printed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The user asked it to stop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RequestScript {
    pub path: String,
    pub warning: String,
    pub lines: Vec<ScriptLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScriptLine {
    pub text: String,
    pub outside: bool,
}

wire_enum! {
    RequestOutcome {
        Approved => "approved",
        Denied => "denied",
        Refused => "refused",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DecidedRow {
    pub ws: String,
    pub program: String,
    pub outcome: RequestOutcome,
    pub at: u64,
}

/// `GET /gui/requests`: what waits on the user, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Requests {
    pub rows: Vec<RequestRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<DecidedRow>,
    /// Open root config changes, oldest first. Absent from an older server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RuleRow>,
}

/// A proposed change to the root `config.yml` (`guard propose`). `why` is the agent's own text, never trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RuleRow {
    pub id: String,
    pub ws: String,
    pub why: String,
    pub created_at: u64,
    /// Empty when there is no patch.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diff: String,
    /// Decisions name the digest of the diff they were read against.
    pub digest: String,
    /// Why it can only be rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

/// One change the agent proposed to the user. `why` and `diff` are the agent's own text, never trusted; a decision names `rev`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProposalRow {
    pub ws: String,
    pub id: u64,
    /// The revision the decision is bound to.
    pub rev: u64,
    /// The folder an approval applies the diff in. Absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    pub file: String,
    pub kind: String,
    pub why: String,
    pub diff: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub applied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `diff` with the rest of the file around it, as one hunk over every line. Absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<String>,
    /// Why there is no `whole`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unshown: Option<String>,
}

/// `GET /gui/proposals`: the proposals open for a decision (pending, or sent back with a change), by workspace and number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Proposals {
    pub rows: Vec<ProposalRow>,
}

wire_enum! {
    /// What unblocks an armada's item.
    ArmadaMode {
        Merge => "merge",
        Pr => "pr",
    }
}

wire_enum! {
    /// Where an armada's item is.
    ArmadaStatus {
        Pending => "pending",
        Running => "running",
        PrOpen => "pr-open",
        Merged => "merged",
        Dropped => "dropped",
        Stalled => "stalled",
    }
}

/// One work item of an armada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArmadaItem {
    /// `<repo>#<id>`, what `after` and `focus` name.
    pub key: String,
    pub repo: String,
    pub id: String,
    pub title: String,
    /// The keys of the items this one waits on: the dependency edges.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    pub status: ArmadaStatus,
    /// Blocked by its agent, with its workspace frozen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Its workspace waits on the user or is iceboxed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// Why it is stalled, blocked or being retried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    /// The PR's page, for a repo on GitHub.
    #[serde(rename = "prUrl", default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
}

/// One armada, its items in the order it lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Armada {
    pub name: String,
    pub mode: ArmadaMode,
    pub paused: bool,
    /// When it was created, so a removal can tell it from a later one of the same name.
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    /// The key of the item to finish first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    /// Set for the loop queue: the most of its items at once.
    #[serde(rename = "atOnce", default, skip_serializing_if = "Option::is_none")]
    pub at_once: Option<u32>,
    /// How far ahead its work goes, 1 first; unset counts as 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u32>,
    pub items: Vec<ArmadaItem>,
}

wire_enum! {
    RepoState {
        Passing => "passing",
        Failing => "failing",
        Running => "running",
        NoCi => "noCi",
        NoGithub => "noGithub",
        NotRead => "notRead",
    }
}

/// A registered repo and its default branch's last CI read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Repo {
    pub repo: String,
    pub state: RepoState,
    /// Present only for a state that was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<MainCi>,
    /// Present for a repo whose `release` config says how it releases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<RepoRelease>,
    /// The workspace whose agent fixes this repo's main, while it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

/// What a repo has released and what is merged and not out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoRelease {
    /// The latest release's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// Merged and not released, newest first; absent when it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Vec<Unreleased>>,
    /// What the latest release added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last: Vec<Unreleased>,
    /// `pending` holds only the newest of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The steps the pending merges take to release, in order; empty when nothing is pending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<ReleaseStep>,
}

wire_enum! {
    ReleaseStepKind {
        Merged => "merged",
        Ci => "ci",
        Tag => "tag",
        Build => "build",
        Approval => "approval",
        Staging => "staging",
        Production => "production",
    }
}

wire_enum! {
    ReleaseStepState {
        NotReached => "not-reached",
        Running => "running",
        Waiting => "waiting",
        Done => "done",
        Failed => "failed",
    }
}

/// One step on the way to release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReleaseStep {
    pub kind: ReleaseStepKind,
    pub state: ReleaseStepState,
    /// Such as the tag, or how many merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A merged PR in a release, or waiting for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Unreleased {
    pub pr: u64,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When it merged, in epoch milliseconds.
    pub at: u64,
    /// Waiting longer than the repo's `release.stale-after`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// Merged after the commit the repo's release steps describe.
    #[serde(
        default,
        rename = "afterSteps",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub after_steps: bool,
}

/// Where a removed workspace's merged change is on the way to release. With no step and no release, it waits for
/// the next one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FinishedRelease {
    pub repo: String,
    /// The steps that release it, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<ReleaseStep>,
    /// The release that holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
}

/// `GET /view/repos`: every registered repo, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Repos {
    pub repos: Vec<Repo>,
}

/// `GET /view/checkout/<repo>`: a repo's read-only checkout of its default branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoCheckout {
    pub repo: String,
    pub dir: String,
    /// When the last sync ended, in epoch milliseconds; absent while the first one runs.
    #[serde(rename = "checkedAt", default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<u64>,
    /// Why the last sync did not bring the checkout to the default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The command of the repo's `ide`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
}

/// An armada that closed, whose summary is still read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClosedArmada {
    pub name: String,
    /// In epoch milliseconds.
    #[serde(rename = "closedAt")]
    pub closed_at: u64,
    pub total: u32,
}

/// Steps of one ticket or of them all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SummarySteps {
    pub done: u32,
    pub total: u32,
    pub failed: u32,
}

/// Local checks: every run, and the commands whose last run did not pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SummaryChecks {
    pub run: u64,
    pub failed: u64,
}

/// A ticket's pull request with its CI and review state, as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SummaryPr {
    pub number: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `merged`, `closed` or how the open PR stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// GitHub's review decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default)]
    pub passed: u64,
    #[serde(default)]
    pub pending: u64,
    /// The names of the failing CI checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<String>,
}

/// One ticket of an armada's summary; a figure is absent when nothing recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArmadaSummaryRow {
    pub key: String,
    pub title: String,
    pub status: ArmadaStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The workspace was removed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Its finished record is still held.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recorded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<SummarySteps>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<SummaryPr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<SummaryChecks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// From the ticket's start to it landing, or to now.
    #[serde(rename = "tookMs", default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// Its workspace's totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostTotals>,
    /// What it needs from the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
}

/// The rows summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArmadaTotals {
    /// The totals of the tickets' workspaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostTotals>,
    pub steps: SummarySteps,
    pub checks: SummaryChecks,
    pub prs: u32,
    #[serde(rename = "prsFailing")]
    pub prs_failing: u32,
    pub tokens: u64,
    /// From the armada's creation to it closing, or to now.
    #[serde(rename = "tookMs", default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    pub needs: u32,
}

/// `GET /view/armadas/<name>`: what one armada, open or closed, did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArmadaSummary {
    pub name: String,
    #[serde(rename = "closedAt", default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    pub totals: ArmadaTotals,
    pub rows: Vec<ArmadaSummaryRow>,
}

wire_enum! {
    /// What a milestone says happened to a PR.
    MilestoneKind {
        Opened => "opened",
        Merged => "merged",
        Approved => "approved",
        ReviewRequested => "review-requested",
        Pushed => "pushed",
    }
}

/// One entry of the milestone log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Milestone {
    /// When the server saw it, in milliseconds since the epoch.
    pub at_ms: u64,
    pub kind: MilestoneKind,
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// The workspace that claimed the PR's branch when it was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    /// Who approved, or whose PR asks for your review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// `GET /view/milestones`: the newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Milestones {
    pub entries: Vec<Milestone>,
}

/// `GET /view/armadas`: every armada, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Armadas {
    pub armadas: Vec<Armada>,
    /// The closed armadas, the last closed first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<ClosedArmada>,
    /// The armadas whose file the server could not read, which the list leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<UnreadableArmada>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UnreadableArmada {
    pub name: String,
    pub error: String,
}

wire_enum! {
    /// How a removed workspace left.
    DepartureOutcome {
        Merged => "merged",
        Closed => "closed",
        Removed => "removed",
    }
}

/// One removed workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Departure {
    pub ws: String,
    pub outcome: DepartureOutcome,
    /// In epoch milliseconds.
    #[serde(rename = "atMs")]
    pub at_ms: u64,
}

wire_enum! {
    /// What a tracker item is in its hierarchy.
    IndexKind {
        Ticket => "ticket",
        Epic => "epic",
        Initiative => "initiative",
    }
}

wire_enum! {
    /// Where a PR of the work index stands.
    IndexPrState {
        Open => "open",
        Merged => "merged",
        Closed => "closed",
    }
}

wire_enum! {
    /// A PR's checks, rolled up.
    IndexChecks {
        Passing => "passing",
        Pending => "pending",
        Failing => "failing",
    }
}

/// A ticket tied to local work. A field no cache holds, or holds only stale, is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IndexTicket {
    /// The tracker's key, or `repo#number`.
    pub key: String,
    pub kind: IndexKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The tracker's status name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// `new`, `indeterminate` or `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// The `key` of the parent's row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The workspace that claims it, else the one that finished it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// A PR tied to local work. A field no cache holds, or holds only stale, is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IndexPr {
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<IndexPrState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<IndexChecks>,
    /// The review decision on the PR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The `key` of its ticket's row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// `GET /view/work-index`: every ticket and PR tied to local work, from caches only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkIndex {
    pub tickets: Vec<IndexTicket>,
    pub prs: Vec<IndexPr>,
}

/// `GET /view/departures`: the workspaces removed lately, the last removed first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Departures {
    pub departures: Vec<Departure>,
}

/// `GET /view/labels`: what each workspace is called where a screen would name it, removed ones included. A workspace
/// with no title is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Labels {
    pub labels: BTreeMap<String, String>,
}

impl Labels {
    /// The title of `ws`, else its name.
    #[must_use]
    pub fn of<'name>(&'name self, ws: &'name str) -> &'name str {
        self.labels.get(ws).map_or(ws, String::as_str)
    }
}

/// The armada item a workspace works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RowArmada {
    pub name: String,
    /// The item's key.
    pub item: String,
}

/// A line range the agent flagged for the reviewer.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct Risk {
    pub repo: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(u64, u64)>,
    pub why: String,
}

/// A workspace waiting on the local review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewRow {
    pub ws: String,
    pub summary: String,
    /// ISO time the work was marked ready.
    pub since: String,
    pub claims: Vec<String>,
    pub iceboxed: bool,
    pub risks: Vec<Risk>,
}

/// `GET /gui/review`: the workspaces ready for local review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Review {
    pub rows: Vec<ReviewRow>,
}

/// One finding held for the user to post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HeldFinding {
    /// Stable within one hold.
    pub id: u64,
    pub severity: FindingSeverity,
    pub persona: String,
    pub file: String,
    pub line: u64,
    pub summary: String,
    pub detail: String,
    pub suggestion: String,
    /// Whether posting the review sends it.
    pub send: bool,
}

/// The review prepared for one PR head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HeldFindings {
    /// The commit the findings were prepared for.
    pub head: String,
    /// ISO time they were held.
    pub at: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub does: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked: Vec<HeldCheck>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skim: String,
    /// The key changes, most important first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<HeldChange>,
    pub findings: Vec<HeldFinding>,
}

/// A key change of the reviewed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HeldChange {
    pub file: String,
    /// First and last line on the new side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(u64, u64)>,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HeldCheck {
    pub check: String,
    pub result: String,
    pub ok: bool,
    /// The local check command that was run, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewProgress {
    pub done: u64,
    pub total: u64,
}

/// A question the user asked about the PR under review, and the agent's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewAsk {
    pub id: u64,
    /// The PR and the file and line in view when it was asked.
    pub about: String,
    pub question: String,
    /// Absent until the agent answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// A line comment the user wrote, sent with the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewDraft {
    pub id: u64,
    pub file: String,
    pub line: u64,
    /// On the removed side of the diff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    pub body: String,
    /// Written for another head than the held one, so it is sent in the review's text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// The held finding it is sent instead of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<u64>,
}

/// `GET /view/held/<ws>`: a review workspace's PR and what is held for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct HeldReview {
    pub ws: String,
    /// The GitHub `owner/name` of the PR.
    pub slug: String,
    pub pr: u64,
    pub status: EnvStatus,
    /// The PR's base branch, when the reviews list names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The newest PR head known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_head: Option<String>,
    /// Absent until the panel has held its findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldFindings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ReviewProgress>,
    /// Whether the PR moved past the held head; absent when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_commits: Option<bool>,
    /// Oldest first, for this PR only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<ReviewAsk>,
    /// Oldest first, for this PR only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<ReviewDraft>,
    /// The overall comment to send instead of the held summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The agent was asked for the overall comment and has not answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary_asked: bool,
    /// Changes with every edit of the drafts or the overall comment; a send passes it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafts_rev: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrThreadComment {
    pub author: String,
    pub bot: bool,
    pub at: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// In the viewer's pending review: only they see it until the review is submitted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrThread {
    pub id: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// The first line of a comment on a range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u64>,
    pub old: bool,
    pub resolved: bool,
    pub outdated: bool,
    pub comments: Vec<PrThreadComment>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrThreads {
    pub threads: Vec<PrThread>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One file with staged changes.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct FileIndex {
    pub path: String,
    /// Lines of `HEAD` the index changes.
    pub staged: Vec<Span>,
    /// Lines of the worktree the index does not hold yet.
    pub unstaged: Vec<Span>,
}

/// One side of a hunk header: the first line and how many. No lines means "after `start`".
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct Span {
    pub start: u32,
    pub len: u32,
}

/// One repo's part of a workspace diff.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct RepoDiff {
    /// The repo folder, relative to the workspace.
    pub repo: String,
    /// The text of `git diff`.
    pub diff: String,
    /// The ref a branch diff was taken against; absent for a working tree diff and when no base was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The noise analysis of `diff`; absent when it failed, and then everything is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<DiffNotes>,
    /// The files with staged changes; absent outside the uncommitted scope and when git could not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<Vec<FileIndex>>,
    /// Why this repo could not be read; `diff` is then empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `GET /view/diff/<ws>`.
#[derive(
    Default,
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct DiffView {
    /// Each repo of the workspace, in name order.
    pub repos: Vec<RepoDiff>,
    /// The turn shown, in the turn scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnSpan>,
    /// Why there is nothing to show, when an empty diff would not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The held review findings to draw on the diff.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<Risk>,
    /// The agent's recent edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<Edits>,
}

#[derive(
    Default,
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct Edits {
    pub seq: u64,
    pub latest: Option<EditedFile>,
    pub recent: Vec<EditedFile>,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct EditedFile {
    pub repo: String,
    pub path: String,
}

/// One held review finding on a line of the diff.
#[derive(
    Hash,
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct HeldMark {
    /// Empty when the workspace holds no repo that matches the reviewed PR.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    /// Relative to the repo.
    pub file: String,
    /// In the new file.
    pub line: usize,
    pub severity: FindingSeverity,
    /// Whether the review sends it.
    pub keep: bool,
    /// The checkout left the commit the finding was prepared for, so `line` may point elsewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub summary: String,
}

/// Turns are named by when they began (ms).
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[rkyv(derive(Debug))]
pub struct TurnSpan {
    pub at: u64,
    /// The newest turn; a read that names no turn shows it.
    pub latest: bool,
    /// Local time of day, `HH:MM`.
    pub clock: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiffPanel {
    pub seq: u64,
    pub open: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub repos: Vec<RepoDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A commit no remote branch holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LocalCommit {
    pub sha: String,
    pub subject: String,
}

/// A file that differs from `HEAD`, or that git does not track yet. A binary file has no line counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LocalFile {
    pub path: String,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

/// What of a repo's branch GitHub already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SafeWork {
    /// The branch's commits past the default branch that a remote has; absent when git cannot tell.
    pub commits: Option<u64>,
    /// The pull request the workspace claims.
    pub pr: Option<u64>,
    #[serde(
        rename = "reviewComments",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub review_comments: Option<u64>,
}

/// What of one repo exists only on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoLocalWork {
    pub repo: String,
    /// The checked-out branch; absent when detached.
    pub branch: Option<String>,
    pub commits: Vec<LocalCommit>,
    pub uncommitted: Vec<LocalFile>,
    pub untracked: Vec<LocalFile>,
    pub safe: SafeWork,
    /// Why a backup cannot hold this repo's work; the lists may be incomplete then.
    pub blocked: Option<String>,
}

/// `GET /view/local/<ws>`: the work of a workspace that removing it would lose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LocalWork {
    pub ws: String,
    /// Names each repo's commit and files as listed here; a removal that backs them up takes it back.
    pub digest: String,
    pub repos: Vec<RepoLocalWork>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopEditor {
    pub name: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopMenuButton {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TopKeyAction {
    Open { url: String },
    Start { repo: String, id: String },
    Stop { repo: String, id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopKey {
    pub key: String,
    #[serde(flatten)]
    pub action: TopKeyAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BindingRow {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// A window chord that presses one of the window's own; the window does that itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press: Option<String>,
    pub digest: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Bindings {
    pub bindings: Vec<BindingRow>,
    /// The desktop window's chords, `bindings.gui`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub window: Vec<BindingRow>,
    /// The PR list's keys, `bindings.prs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<BindingRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopMenu {
    pub ws: String,
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<TopEditor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
    pub buttons: Vec<TopMenuButton>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<TopKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<TopMenuPr>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopMenuPr {
    pub url: String,
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// Absent when the pull request is merged or not listed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<TopWatch>,
    /// What the watch gave up nudging about, on a flagged pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flagged: Option<TopFlagged>,
    pub entries: Vec<TopMenuPrEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopFlagged {
    pub nudges: u64,
    pub about: String,
}

wire_enum! {
    TopWatch {
        Watching => "watching",
        Paused => "paused",
        Stuck => "stuck",
        Off => "off",
        Pending => "pending",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TopMenuPrEntry {
    pub act: TopMenuPrAct,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum TopMenuPrAct {
    Update,
    Rerun,
    Auto,
    NoAuto,
    Watch,
    Wake,
}

/// What starts a workspace's agent in a GUI-hosted terminal (`GET /ws/<ws>/spawn/agent`).
///
/// `env` holds only what the launch adds or overrides; the host keeps the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpawnSpec {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn a_stats_row_from_an_older_server_reads_its_added_counts_as_zero() {
        let row: StatsRow = serde_json::from_str(
            r#"{"key":"k","findings":2,"actioned":1,"notActioned":1,"pending":0,"byReason":{},
                "overlapping":0,"unique":1,"ignored":0,"noise":0,"decided":2,"uniqueActioned":1}"#,
        )
        .expect("reads");

        assert_eq!((row.findings, row.left, row.duplicates), (2, 0, 0));
    }

    #[rstest]
    #[case::same(2, Compat::Match)]
    #[case::newer(3, Compat::ServerNewer)]
    #[case::older(1, Compat::ServerOlder)]
    fn version_mismatch_is_named(#[case] server: u32, #[case] want: Compat) {
        assert_eq!(compat(server), want);
    }

    #[test]
    fn hello_is_camel_case() {
        let text = serde_json::to_string(&Hello {
            schema_version: SCHEMA_VERSION,
        })
        .unwrap();
        assert_eq!(text, r#"{"schemaVersion":2}"#);
    }
}
