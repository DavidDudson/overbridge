//! The Perf views: what the Perf pane reads from `perf.json` and `usage.json`, typed. Every figure and every row
//! order comes from `ob-perf`.

#![expect(
    clippy::module_name_repetitions,
    reason = "the schemas' definitions are flat, so each model names Perf itself"
)]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Number;

open_enum! {
    /// What a group of processes belongs to.
    ProcKind {
        Workspace => "workspace",
        Orchestration => "orchestration",
        Session => "session",
        Server => "server",
        Stray => "stray",
        Gone => "gone",
    }
}

/// How often one thing ran and how long it took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfTally {
    pub name: String,
    pub count: Number,
    pub ms: Number,
    pub mean_ms: Number,
}

/// The check runs of one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfCheckGroup {
    pub name: String,
    pub count: Number,
    pub ms: Number,
    pub mean_ms: Number,
    pub failed: Number,
    pub queued_ms: Number,
}

/// What the turns that invoked a skill spent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfSkill {
    pub name: String,
    pub turns: Number,
    pub tokens: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<Number>,
}

/// Token counts. `hit_pct` is absent when nothing was read, `mean_context` is per turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfTokens {
    pub input: Number,
    pub output: Number,
    pub cache_create: Number,
    pub cache_read: Number,
    pub thinking: Number,
    pub calls: Number,
    pub turns: Number,
    pub peak_context: Number,
    pub mean_context: Number,
    pub sidechain_calls: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_pct: Option<Number>,
}

/// Cost over the turns that could be priced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfCost {
    pub usd: Number,
    pub priced: Number,
    pub unpriced: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_per_turn: Option<Number>,
}

/// Context compactions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfCompaction {
    pub count: Number,
    pub auto: Number,
    pub manual: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_before: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_after: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns_between: Option<Number>,
}

/// Subagent runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfSubagents {
    pub count: Number,
    pub ms: Number,
    pub measured: Number,
    pub tokens: Number,
    pub cost: PerfCost,
}

/// What the person typed and answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfHuman {
    pub prompts: i64,
    pub auto: i64,
    pub measured: i64,
    pub chars: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_chars: Option<Number>,
    pub max_chars: i64,
    pub buckets: Vec<i64>,
    pub questions_asked: i64,
    pub questions_answered: i64,
    pub questions_declined: i64,
    pub permissions_asked: i64,
    pub permissions_answered: i64,
    pub permissions_declined: i64,
}

/// The folded history of a window, for all workspaces or one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfSummary {
    pub sessions: Number,
    pub turns: Number,
    pub turn_ms: Number,
    pub active_ms: Number,
    pub model_ms: Number,
    pub tool_ms: Number,
    pub permission_ms: Number,
    pub permissions: Number,
    pub question_ms: Number,
    pub questions: Number,
    pub blocked_ms: Number,
    pub idle_ms: Number,
    pub away_ms: Number,
    pub tool_calls: Number,
    pub max_calls_per_turn: Number,
    pub check_runs: Number,
    pub check_ms: Number,
    pub tokens: PerfTokens,
    pub cost: PerfCost,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<PerfCompaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<PerfSubagents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human: Option<PerfHuman>,
    pub tools: Vec<PerfTally>,
    pub bash: Vec<PerfTally>,
    pub checks: Vec<PerfCheckGroup>,
    pub skills: Vec<PerfTally>,
    pub skill_tokens: Vec<PerfSkill>,
}

/// One lifecycle stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfStage {
    pub stage: String,
    pub entries: Number,
    pub reentries: Number,
    pub wall_ms: Number,
    pub turns: Number,
    pub turn_ms: Number,
    pub input_tokens: Number,
    pub output_tokens: Number,
    pub subagent_tokens: Number,
    pub cost_usd: Number,
    pub subagent_cost_usd: Number,
    pub checks: Number,
    pub check_failures: Number,
    pub external_wait_ms: Number,
}

/// A workspace whose processes the reclaimer stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfReclaim {
    pub ws: String,
    pub count: Number,
    pub cpu: Number,
    pub memory: Number,
    pub slept: Number,
    pub reniced: Number,
    pub slept_ms: Number,
    pub last_at: Number,
    pub last: String,
}

/// One pull request of the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfPr {
    pub ws: String,
    pub repo: String,
    pub number: Number,
    pub state: String,
    pub turns: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Number>,
    pub unpriced_turns: Number,
    pub check_reruns: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits_after_open: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_to_green_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_to_merge_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_to_merge_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_wait_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_resolve_ms: Option<Number>,
}

/// A workspace from creation to merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfCycle {
    pub ws: String,
    pub items: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_first_commit_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pr_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_merge_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_ms: Option<Number>,
}

/// Check queue wait by cause.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfWaits {
    pub queue: Number,
    pub head_of_line: Number,
    pub parallel: Number,
    pub heavy: Number,
    pub load: Number,
    pub cpu: Number,
    pub overhead: Number,
    pub detached: Number,
}

/// Queue pressure in one hour of the day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfHour {
    pub hour: Number,
    pub runs: Number,
    pub waited: Number,
    pub queued_ms: Number,
    pub depth_sum: Number,
    pub max_depth: Number,
    pub cap_ms: Number,
    pub gate_ms: Number,
    pub waits_ms: PerfWaits,
}

/// Check queue pressure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfPressure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<Number>,
    pub runs: Number,
    pub waited: Number,
    pub queued_ms: Number,
    pub max_depth: Number,
    pub cap_ms: Number,
    pub gate_ms: Number,
    pub waits_ms: PerfWaits,
    pub unattributed_ms: Number,
    pub untracked_ms: Number,
    pub hours: Vec<PerfHour>,
}

/// A command by how long it took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfCommand {
    pub source: String,
    pub label: String,
    pub kind: String,
    pub count: i64,
    pub ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<i64>,
    pub max_ms: i64,
    pub failed: i64,
    pub queued_ms: i64,
    pub fulls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_context: Option<i64>,
}

/// A claim with no turn in a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfIdle {
    pub ws: String,
    pub idle_days: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_at: Option<Number>,
}

/// What the dashboard shows beyond the rows of the other views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfDashboard {
    pub summary: PerfSummary,
    pub stages: Vec<PerfStage>,
    pub reclaims: Vec<PerfReclaim>,
    pub prs: Vec<PerfPr>,
    pub cycles: Vec<PerfCycle>,
    pub pressure: PerfPressure,
    pub idle: Vec<PerfIdle>,
    pub idle_days: Number,
    pub slowest: Vec<PerfCommand>,
}

/// One workspace of the sessions view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfWorkspace {
    pub ws: String,
    pub summary: PerfSummary,
    pub stages: Vec<PerfStage>,
}

/// One check group of a repo, with the commands it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfRepoGroup {
    pub name: String,
    pub count: Number,
    pub ms: Number,
    pub failed: Number,
    pub queued_ms: Number,
    pub fulls: Vec<String>,
}

/// One repo of the sessions view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfRepo {
    pub repo: String,
    pub count: Number,
    pub ms: Number,
    pub queued_ms: Number,
    pub failed: Number,
    pub groups: Vec<PerfRepoGroup>,
}

/// One refusal case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfDenial {
    pub source: String,
    pub rule: String,
    pub reason: String,
    pub count: i64,
    pub workspaces: Vec<String>,
    pub tools: Vec<String>,
    pub command_classes: Vec<String>,
    pub first_at: i64,
    pub last_at: i64,
}

/// Average, 95th percentile and maximum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfStat {
    pub avg: Number,
    pub p95: Number,
    pub max: Number,
}

/// The memory and CPU of one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfUsage {
    pub ws: String,
    pub samples: i64,
    pub covered_ms: i64,
    pub mem_kb: PerfStat,
    pub cpu: PerfStat,
    pub procs_max: i64,
    pub last_at: i64,
    pub last_mem_kb: Number,
    pub last_cpu: Number,
    pub last_procs: i64,
}

/// One of Claude's usage limit windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfLimit {
    pub pct: PerfStat,
    pub last_pct: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn_per_hour: Option<Number>,
}

/// Claude's usage limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<PerfLimit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<PerfLimit>,
}

/// The whole machine. A series holds one value per bucket, `null` where no sample falls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfMachine {
    pub samples: i64,
    pub covered_ms: Number,
    pub pressure_ms: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_stat: Option<PerfStat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_stat: Option<PerfStat>,
    pub mem_used_pct: PerfStat,
    pub swap_used_pct: PerfStat,
    pub mem_avail_min_kb: Number,
    pub mem_total_kb: Number,
    pub last_at: i64,
    pub cpu: Vec<Option<Number>>,
    pub mem: Vec<Option<Number>>,
    pub load: Vec<Option<Number>>,
    pub stall: Vec<Option<Number>>,
}

/// The operation an error failed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfErrorOp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<bool>,
}

/// One internal error, by fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfError {
    pub component: String,
    pub message: String,
    pub count: i64,
    pub first_at: i64,
    pub last_at: i64,
    pub workspaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub fatal: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<PerfErrorOp>,
}

/// `GET /view/perf/<window>`: one window of history. `at` is when the views were computed; `problem` says why they are not current. Rows are in the order the Perf pane shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Perf {
    pub window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub dashboard: PerfDashboard,
    pub workspaces: Vec<PerfWorkspace>,
    pub repos: Vec<PerfRepo>,
    pub commands: Vec<PerfCommand>,
    pub denials: Vec<PerfDenial>,
    pub usage: Vec<PerfUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<PerfLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<PerfMachine>,
    pub errors: Vec<PerfError>,
}

/// A process and the processes it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfProc {
    pub pid: i64,
    pub comm: String,
    pub label: String,
    pub cpu_pct: Number,
    pub rss_kb: Number,
    pub children: Vec<Self>,
}

/// A running subagent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfSubagent {
    pub id: String,
    pub kind: String,
}

/// One workspace's (or stray session's) processes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerfProcGroup {
    pub name: String,
    pub kind: ProcKind,
    pub urgent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub procs: i64,
    pub cpu_pct: Number,
    pub rss_kb: Number,
    pub roots: Vec<PerfProc>,
    pub subagents: Vec<PerfSubagent>,
}

/// `GET /view/procs`: the latest process sample, taken `at`; absent before the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Procs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub groups: Vec<PerfProcGroup>,
}
