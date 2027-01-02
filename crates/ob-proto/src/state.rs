//! `<meta>/state.json`: the workspaces, claims and watched PRs every overbridge process shares.
//!
//! Every record keeps the fields it does not name in `extra`, so a process older than the writer rewrites
//! a record without dropping what it cannot read.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::extra::Extra;

open_enum! {
    /// The agent a workspace runs.
    AgentKind { Claude => "claude" }
}

open_enum! {
    /// What removed a workspace.
    CleanupCause {
        Cleanup => "cleanup",
        Merged => "merged",
        SessionEnded => "session-ended",
        Kill => "kill",
        Watching => "watching",
        Paused => "paused",
    }
}

open_enum! {
    /// How a finished workspace removal ended.
    CleanupOutcome { Removed => "removed", Failed => "failed" }
}

open_enum! {
    /// A stage of the workspace's progress bar.
    Stage {
        Plan => "plan",
        Implement => "implement",
        Check => "check",
        CheckFix => "check-fix",
        Review => "mob-review",
        ReviewFix => "review-fix",
        Pr => "pr",
        Ci => "ci",
        CiFix => "ci-fix",
        AiReview => "ai-review",
        AiFix => "ai-fix",
        HumanReview => "human-review",
        HumanFix => "human-fix",
        SyncMain => "sync-main",
        Mergeable => "mergeable",
        Merged => "merged",
    }
}

open_enum! {
    /// What became of a removed workspace's PR.
    PrFate { Open => "open", Merged => "merged", Closed => "closed" }
}

open_enum! {
    /// Why a workspace that would be removed by itself is kept.
    RemovalBlock { MergedUnsaved => "merged-unsaved" }
}

open_enum! {
    /// Why a workspace is iceboxed.
    IceboxReason {
        Frozen => "frozen",
        Blocked => "blocked",
        Paused => "paused",
        LocalReview => "local review",
        CheckWait => "check-wait",
        InboxWait => "inbox-wait",
        ArmadaPaused => "armada-paused",
    }
}

/// Every form `overbridge wait --until` takes.
pub const WAIT_FORMS: &str = "pr-merged:<pr>, pr-broken:<pr>, pr-passes:<pr> (owner/name#n or a PR URL), issue-pr:<issue> (has an open PR), issue-merged:<issue> (a PR of it merged), issue-closed:<issue>, main-passes:<repo>, run-done:<repo>/<workflow file such as release.yml>@<branch or tag> (a run of it finishes), cpu-below:<percent>/<window such as 10m>, after:<time such as 30m, 2h or 1d, or an ISO UTC time>";

open_enum! {
    /// What a wait waits for.
    WaitKind {
        PrMerged => "pr-merged",
        PrBroken => "pr-broken",
        PrPasses => "pr-passes",
        After => "after",
        IssuePr => "issue-pr",
        IssueMerged => "issue-merged",
        IssueClosed => "issue-closed",
        MainPasses => "main-passes",
        CpuBelow => "cpu-below",
        RunDone => "run-done",
    }
}

open_enum! {
    /// Where a review environment is.
    EnvStatus {
        Queued => "queued",
        Preparing => "preparing",
        Ready => "ready",
        Approved => "approved",
        Posted => "posted",
    }
}

/// What a claim was moved from by a re-bind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReboundFrom {
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A branch for work that has no item: a spike, an audit, a chore.
pub const TASK_BRANCH_PREFIX: &str = "task/";

/// A repo's branch and PR claimed by a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebound_from: Option<ReboundFrom>,
    /// The branch this one was cut from and its PR targets, when not the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A background removal in flight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Removing {
    /// ISO time the removal started.
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<CleanupCause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A workspace the sweep judged removable and has not started removing yet; `heads` is each repo's HEAD at the time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MarkedForRemoval {
    pub cause: CleanupCause,
    pub heads: BTreeMap<String, String>,
    /// ISO time the sweep first marked it.
    pub at: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A repo whose worktree `icebox --drop-worktree` removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DroppedRepo {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A workspace that another one waits on, with its claim as it was when the block was set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkspaceBlocker {
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A PR a workspace waits on, whoever opened it: `slug` is its `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PrBlocker {
    pub slug: String,
    pub pr: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A blocker that went without merging: when (ISO) and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BlockGone {
    pub at: String,
    pub why: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The head a PR blocker already had failed CI or a conflict on when the block was set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BlockSeen {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What an iceboxed workspace waits on. A workspace block sets `on`, a PR block sets `on_pr` (stored as
/// `onPr`, never `on`, because a build that predates PR blocks reads `on.ws` and would mark it gone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Blocked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<WorkspaceBlocker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_pr: Option<PrBlocker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<BlockGone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<BlockSeen>,
    /// The armada whose item it waits on; that armada thaws it, and a task message does too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armada: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One condition a workspace waits for; the first one met wakes it.
///
/// `slug` and `number` name a PR or issue, `repo` a registered repo, with `workflow` and `branch` (a branch or tag) for a workflow run. `at` is epoch ms; `percent` is the CPU average to stay under for `window` ms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Wait {
    pub kind: WaitKind,
    /// ISO time it was registered.
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A paused workspace: no tab, no processes, claims kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Iceboxed {
    pub since: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<Vec<DroppedRepo>>,
    /// Unset on records from before reasons: a blocked one names its blocker, else it is frozen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<IceboxReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Blocked>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// How a held or waiting workspace comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    /// A live trigger resumes it by itself.
    Paused,
    /// Only a person revives it.
    Iceboxed,
    /// It waits for a local review.
    LocalReview,
}

impl Standing {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Iceboxed => "iceboxed",
            Self::LocalReview => "local review",
        }
    }

    /// The words that follow `<workspace> is`.
    #[must_use]
    pub const fn phrase(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Iceboxed => "iceboxed",
            Self::LocalReview => "in local review",
        }
    }
}

/// Whether the armada item `item` (`repo#id`) will not land by itself. `items` is its armada's items, true for a
/// stalled one; a missing item was dropped from it.
#[must_use]
pub fn item_lost(items: &BTreeMap<String, bool>, item: &str) -> bool {
    items.get(item).copied().unwrap_or(true)
}

/// The standing of a stored workspace record. `items_of` reads an armada's items; an armada it cannot read says nothing.
#[must_use]
pub fn record_standing(
    record: &serde_json::Map<String, serde_json::Value>,
    items_of: impl Fn(&str) -> Option<BTreeMap<String, bool>>,
) -> Option<Standing> {
    let stranded = record.get("stranded").is_some_and(|mark| !mark.is_null());

    if let Some(held) = record.get("iceboxed").filter(|held| !held.is_null()) {
        return Some(
            Iceboxed::deserialize(held).map_or(Standing::Iceboxed, |ice| {
                let unmet = stranded && ice.waits_would_resume();

                ice.standing(unmet || ice.lost(items_of))
            }),
        );
    }

    record
        .get("waits")
        .and_then(serde_json::Value::as_array)
        .filter(|waits| !waits.is_empty())
        .map(|_| IceboxReason::InboxWait.standing(stranded))
}

impl IceboxReason {
    /// The one derivation of a held workspace's standing. `dead` says its trigger can no longer fire.
    #[must_use]
    pub const fn standing(&self, dead: bool) -> Standing {
        match self {
            Self::LocalReview => Standing::LocalReview,
            Self::Blocked | Self::Paused | Self::CheckWait | Self::InboxWait if !dead => {
                Standing::Paused
            }
            Self::Blocked
            | Self::Paused
            | Self::CheckWait
            | Self::InboxWait
            | Self::Frozen
            | Self::ArmadaPaused
            | Self::Unrecognized(_) => Standing::Iceboxed,
        }
    }
}

impl Workspace {
    /// How a message about a held workspace names it, as in `<workspace> is paused`.
    #[must_use]
    pub fn held_phrase(
        &self,
        items_of: impl Fn(&str) -> Option<BTreeMap<String, bool>>,
    ) -> &'static str {
        let lost = self.iceboxed.as_ref().is_some_and(|ice| ice.lost(items_of));

        self.standing(lost).unwrap_or(Standing::Iceboxed).phrase()
    }

    /// Why the watch found that none of its waits can be met any more.
    #[must_use]
    pub fn stranded(&self) -> Option<&str> {
        self.extra.get("stranded")?.get("why")?.as_str()
    }

    /// None for a workspace that is neither held nor waiting. `lost` is a dead trigger that state does not record,
    /// such as a stalled armada item.
    #[must_use]
    pub fn standing(&self, lost: bool) -> Option<Standing> {
        let stranded = self.stranded().is_some();

        match &self.iceboxed {
            Some(ice) => Some(ice.standing(lost || (stranded && ice.waits_would_resume()))),
            None if self.waits.as_ref().is_some_and(|waits| !waits.is_empty()) => {
                Some(IceboxReason::InboxWait.standing(lost || stranded))
            }
            None => None,
        }
    }
}

impl Iceboxed {
    /// Whether only its waits resume it, so that unmet waits leave it dead. A check or a blocker wakes it anyway.
    fn waits_would_resume(&self) -> bool {
        matches!(self.reason(), IceboxReason::InboxWait)
    }

    /// Whether the armada item it is blocked on is stalled or gone.
    #[must_use]
    pub fn lost(&self, items_of: impl Fn(&str) -> Option<BTreeMap<String, bool>>) -> bool {
        self.blocked
            .as_ref()
            .and_then(|on| {
                let items = items_of(on.armada.as_deref()?)?;
                let item = on.extra.get("onItem")?.as_str()?;

                Some(item_lost(&items, item))
            })
            .unwrap_or(false)
    }

    /// `lost` is a dead trigger that the record does not say.
    #[must_use]
    pub fn standing(&self, lost: bool) -> Standing {
        let gone = self.blocked.as_ref().is_some_and(|on| on.gone.is_some());

        self.reason().standing(lost || gone)
    }

    /// The icebox reason; a record without one is blocked if it names a blocker, else frozen.
    #[must_use]
    pub fn reason(&self) -> IceboxReason {
        self.reason.clone().unwrap_or_else(|| {
            if self.blocked.is_some() {
                IceboxReason::Blocked
            } else {
                IceboxReason::Frozen
            }
        })
    }
}

/// A review environment: a workspace opened to review someone else's PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewEnv {
    /// The GitHub `owner/name` of the PR under review.
    pub slug: String,
    pub pr: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub status: EnvStatus,
    pub since: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// An admin workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AdminMark {
    pub since: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The agent's recommendation to remove its workspace; `heads` is each repo's HEAD at the time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CleanupMark {
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<String>>,
    pub at: String,
    pub heads: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

open_enum! {
    /// What a task is for.
    TaskKind {
        Impl => "impl",
        Commit => "commit",
        Ack => "ack",
        Ci => "ci",
        Conflict => "conflict",
        Ac => "ac",
    }
}

open_enum! {
    /// How a task ended.
    TaskResult {
        Done => "done",
        Obsolete => "obsolete",
        Skipped => "skipped",
        Blocked => "blocked",
        Failed => "failed",
    }
}

/// A task's resolution, with the reason for anything but `done`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Resolution {
    pub result: TaskResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What triage made of one review comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "result", rename_all = "camelCase")]
pub enum CommentOutcome {
    /// Task `task` fixes it.
    Fix { task: u64 },
    /// Task `task` fixed it in `commit`.
    Met { task: u64, commit: String },
    /// Left as it is, and why.
    Declined { reason: String },
}

/// One posted review comment a triage task holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskComment {
    /// GitHub node id.
    pub id: String,
    /// Author, PR and place, on one line. The text stays in the inbox.
    pub label: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<CommentOutcome>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One entry of a workspace's task list. The title and note are agent text: keep them out of history, stats and perf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub kind: TaskKind,
    /// The tasks that must be met before this one starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<u64>,
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Resolution>,
    /// What raised it, such as `ci:owner/repo#12`; none for a task the agent added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// An inbox message the person did not send opened it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automated: bool,
    /// The review comments a triage task answers for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<TaskComment>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A spot of a diff the agent marked as the riskiest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RiskMark {
    pub repo: String,
    pub file: String,
    /// First and last line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<[u64; 2]>,
    pub why: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The agent's mark that the work is ready for the user's local review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LocalReviewMark {
    pub summary: String,
    pub at: String,
    pub heads: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risks: Option<Vec<RiskMark>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Whether the user approved the local review of `ws` listed as dated `since`.
///
/// The approval names that time, or the `at` of the mark the workspace still holds (an iceboxed row is
/// dated by its icebox). A newer mark is not approved.
#[must_use]
pub fn review_approved(state: &serde_json::Value, ws: &str, since: Option<&str>) -> bool {
    let approved = state
        .get("reviewApproved")
        .and_then(|marks| marks.get(ws))
        .and_then(serde_json::Value::as_str);

    let marked = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .and_then(|record| record.get("localReview"))
        .and_then(|mark| mark.get("at"))
        .and_then(serde_json::Value::as_str);

    approved.is_some() && (approved == since || approved == marked)
}

/// Env and args an agent starts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentLaunch {
    pub env: BTreeMap<String, String>,
    pub args: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One workspace's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "schema", schemars(rename = "WorkspaceState"))]
pub struct Workspace {
    /// ISO time it was created; unset on a record written by an older build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_review: Option<LocalReviewMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<CleanupMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewEnv>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Vec<Wait>>,
    pub repos: BTreeMap<String, Claim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removing: Option<Removing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_error_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_failures: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal_blocked: Option<RemovalBlock>,
    /// Set by `top sweep` while it waits to remove the workspace; `beginRemoval` consumes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked_for_removal: Option<MarkedForRemoval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iceboxed: Option<Iceboxed>,
    /// Started with `--local-dir`: it may read the folders of `guard.local-dirs`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_dir: bool,
    /// Agent-risk settings the user overrode for this workspace, by config key.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, serde_json::Value>,
    /// The agent the workspace runs; Claude when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<AgentLaunch>,
    /// The workspace opted in to language servers (`overbridge lsp enable`). Servers never start for a workspace without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lsp: Option<LspOptIn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A workspace's opt-in to language servers: when (ISO) it was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LspOptIn {
    pub since: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What a watched PR's triggers last fired for, so each fires once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WatchFired {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
    /// The conflicting files the last conflict task named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_files: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_rearmed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retarget: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A PR overbridge watches after its workspace finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct WatchEntry {
    pub repo: String,
    pub slug: String,
    pub branch: String,
    pub pr: u64,
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<AgentLaunch>,
    pub since: String,
    pub noticed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired: Option<WatchFired>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_fired: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One finished removal, kept in state so every sidebar can list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CleanupRecord {
    pub ws: String,
    pub label: String,
    pub at_ms: u64,
    pub outcome: CleanupOutcome,
    pub cause: CleanupCause,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PrFate>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The last nudge of an idle workspace's PR or stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct NudgeRecord {
    pub hash: String,
    pub at: String,
    pub count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flagged: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prs: Option<Vec<String>>,
    /// What a flagged record's nudges were about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The whole `state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub version: u64,
    pub workspaces: BTreeMap<String, Workspace>,
    /// Watched PRs by `owner/name#number`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watching: Option<BTreeMap<String, WatchEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_pid: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unwatched: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_sweep_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_dismissed: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanups: Option<Vec<CleanupRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudges: Option<BTreeMap<String, NudgeRecord>>,
    /// The workspace routed to fix a main-wide CI break, by repo `owner/name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_fix: Option<BTreeMap<String, String>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The state of a machine with no `state.json`: version 1, no workspaces.
impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            workspaces: BTreeMap::new(),
            watching: None,
            watch_at: None,
            watch_pid: None,
            unwatched: None,
            watch_since: None,
            merge_sweep_at: None,
            review_dismissed: None,
            cleanups: None,
            nudges: None,
            main_fix: None,
            extra: Extra::new(),
        }
    }
}
