//! The Perf views: what the Perf pane reads from `perf.json` and `usage.json`, typed. Every figure and every row
//! order comes from `ob-perf`.

#![expect(
    clippy::module_name_repetitions,
    reason = "the schemas' definitions are flat, so each model names Perf itself"
)]

use serde::{Deserialize, Serialize};

use super::{CostBreakdown, Figure};

wire_enum! {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTally {
    pub name: String,
    pub count: Figure,
    pub ms: Figure,
    pub mean_ms: Figure,
}

/// The check runs of one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfCheckGroup {
    pub name: String,
    pub count: Figure,
    pub ms: Figure,
    pub mean_ms: Figure,
    pub failed: Figure,
    pub queued_ms: Figure,
}

/// The input plus output tokens of a `total` that includes `cache`.
#[must_use]
pub fn real_part(total: f64, cache: f64) -> f64 {
    (total - cache).max(0.0)
}

/// What the turns that invoked a skill spent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSkill {
    pub name: String,
    pub turns: Figure,
    /// Input, cache and output tokens.
    pub tokens: Figure,
    /// The cache write and read part of `tokens`, absent when it was not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_tokens: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<Figure>,
}

impl PerfSkill {
    /// Input plus output tokens, none when the cache part was not recorded.
    #[must_use]
    pub fn real_tokens(&self) -> Option<f64> {
        self.cache_tokens
            .map(|cache| real_part(self.tokens.get(), cache.get()))
    }
}

/// Token counts. `hit_pct` is absent when nothing was read, `mean_context` is per turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTokens {
    pub input: Figure,
    pub output: Figure,
    pub cache_create: Figure,
    pub cache_read: Figure,
    pub thinking: Figure,
    pub calls: Figure,
    pub turns: Figure,
    pub peak_context: Figure,
    pub mean_context: Figure,
    pub sidechain_calls: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_pct: Option<Figure>,
}

/// Cost over the turns that could be priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfCost {
    pub usd: Figure,
    pub priced: Figure,
    pub unpriced: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_per_turn: Option<Figure>,
}

/// Context compactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfCompaction {
    pub count: Figure,
    pub auto: Figure,
    pub manual: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_before: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_after: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns_between: Option<Figure>,
}

/// Subagent runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSubagents {
    pub count: Figure,
    pub ms: Figure,
    pub measured: Figure,
    /// Input, cache and output tokens.
    pub tokens: Figure,
    /// The cache write and read part of `tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_tokens: Option<Figure>,
    pub cost: PerfCost,
}

impl PerfSubagents {
    /// Input plus output tokens, none when the cache part was not sent.
    #[must_use]
    pub fn real_tokens(&self) -> Option<f64> {
        self.cache_tokens
            .map(|cache| real_part(self.tokens.get(), cache.get()))
    }
}

/// What the person typed and answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfHuman {
    pub prompts: i64,
    pub auto: i64,
    pub measured: i64,
    pub chars: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_chars: Option<Figure>,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSummary {
    pub sessions: Figure,
    pub turns: Figure,
    pub turn_ms: Figure,
    pub active_ms: Figure,
    pub model_ms: Figure,
    pub tool_ms: Figure,
    pub permission_ms: Figure,
    pub permissions: Figure,
    pub question_ms: Figure,
    pub questions: Figure,
    pub blocked_ms: Figure,
    pub idle_ms: Figure,
    pub away_ms: Figure,
    pub tool_calls: Figure,
    pub max_calls_per_turn: Figure,
    pub check_runs: Figure,
    pub check_ms: Figure,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfStage {
    pub stage: String,
    pub entries: Figure,
    pub reentries: Figure,
    pub wall_ms: Figure,
    pub turns: Figure,
    pub turn_ms: Figure,
    /// Input including cache write and read.
    pub input_tokens: Figure,
    pub output_tokens: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_create_tokens: Option<Figure>,
    /// Input, cache and output tokens of the subagents.
    pub subagent_tokens: Figure,
    /// The cache part of `subagent_tokens`, absent when it was not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_cache_tokens: Option<Figure>,
    pub cost_usd: Figure,
    pub subagent_cost_usd: Figure,
    pub checks: Figure,
    pub check_failures: Figure,
    pub external_wait_ms: Figure,
}

impl PerfStage {
    /// Cache write and read tokens of the turns and subagents, none when any part was not recorded.
    #[must_use]
    pub fn cache_tokens(&self) -> Option<f64> {
        let subagents = self.subagent_cache_tokens.map_or_else(
            || (self.subagent_tokens.get() <= 0.0).then_some(0.0),
            |cache| Some(cache.get()),
        );
        Some(self.cache_read_tokens?.get() + self.cache_create_tokens?.get() + subagents?)
    }

    /// Input plus output tokens of the turns and subagents, none when they cannot be split.
    #[must_use]
    pub fn real_tokens(&self) -> Option<f64> {
        let total = self.input_tokens.get() + self.output_tokens.get() + self.subagent_tokens.get();
        self.cache_tokens().map(|cache| real_part(total, cache))
    }
}

/// A workspace whose processes the reclaimer stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfReclaim {
    pub ws: String,
    pub count: Figure,
    pub cpu: Figure,
    pub memory: Figure,
    pub slept: Figure,
    pub reniced: Figure,
    pub slept_ms: Figure,
    pub last_at: Figure,
    pub last: String,
}

/// One pull request of the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPr {
    pub ws: String,
    pub repo: String,
    pub number: Figure,
    pub state: String,
    pub turns: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Figure>,
    pub unpriced_turns: Figure,
    #[serde(default)]
    pub check_runs: Figure,
    pub check_reruns: Figure,
    /// Feedback loops: entries into a fix stage; none when no stage was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loops: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits_after_open: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_to_green_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_to_merge_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_to_merge_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_wait_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_resolve_ms: Option<Figure>,
}

/// A workspace from creation to merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfCycle {
    pub ws: String,
    pub items: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_first_commit_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pr_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_merge_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_ms: Option<Figure>,
}

/// Check queue wait by cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfWaits {
    pub queue: Figure,
    pub head_of_line: Figure,
    pub parallel: Figure,
    pub heavy: Figure,
    pub load: Figure,
    pub cpu: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Figure>,
    pub overhead: Figure,
    pub detached: Figure,
}

/// Queue pressure in one hour of the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfHour {
    pub hour: Figure,
    pub runs: Figure,
    pub waited: Figure,
    pub queued_ms: Figure,
    pub depth_sum: Figure,
    pub max_depth: Figure,
    pub cap_ms: Figure,
    pub gate_ms: Figure,
    pub waits_ms: PerfWaits,
}

/// Check queue pressure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPressure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<Figure>,
    pub runs: Figure,
    pub waited: Figure,
    pub queued_ms: Figure,
    pub max_depth: Figure,
    pub cap_ms: Figure,
    pub gate_ms: Figure,
    pub waits_ms: PerfWaits,
    pub unattributed_ms: Figure,
    pub untracked_ms: Figure,
    pub hours: Vec<PerfHour>,
}

wire_enum! {
    PerfChip {
        WaitedOnYou => "waited-on-you",
        LowCacheHits => "low-cache-hits",
        ContextFull => "context-full",
        BusyNow => "busy-now",
        OverMemory => "over-memory",
        Failing => "failing",
        Spiky => "spiky",
        Test => "test",
        Build => "build",
        Lint => "lint",
        Slow => "slow",
        Failed => "failed",
        Retried => "retried",
        Large => "large",
        Bash => "bash",
        Repl => "repl",
        Guard => "guard",
        PermissionCheck => "permission-check",
        New => "new",
        LastHour => "last-hour",
        Running => "running",
        Waiting => "waiting",
    }
}

/// Why a row stands out, and the chips it matches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfMarks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<PerfChip>,
}

impl PerfMarks {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.problem.is_none() && self.chips.is_empty()
    }
}

/// A command by how long it took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent filter of the calls view"
)]
pub struct PerfCall {
    pub id: String,
    pub ws: String,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<i64>,
    pub failed: bool,
    pub slow: bool,
    pub retried: bool,
    pub large: bool,
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

/// A claim with no turn in a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfIdle {
    pub ws: String,
    pub idle_days: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_at: Option<Figure>,
}

/// What the dashboard shows beyond the rows of the other views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfDashboard {
    pub summary: PerfSummary,
    /// Workspaces with activity in the window, counted before the row cap.
    #[serde(default)]
    pub workspace_count: Figure,
    pub stages: Vec<PerfStage>,
    pub reclaims: Vec<PerfReclaim>,
    pub prs: Vec<PerfPr>,
    pub cycles: Vec<PerfCycle>,
    pub pressure: PerfPressure,
    pub idle: Vec<PerfIdle>,
    pub idle_days: Figure,
    pub slowest: Vec<PerfCommand>,
}

/// One workspace of the sessions view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfWorkspace {
    pub ws: String,
    pub summary: PerfSummary,
    pub stages: Vec<PerfStage>,
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

/// One check group of a repo, with the commands it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfRepoGroup {
    pub name: String,
    pub count: Figure,
    pub ms: Figure,
    pub failed: Figure,
    pub queued_ms: Figure,
    pub fulls: Vec<String>,
}

/// One repo of the sessions view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfRepo {
    pub repo: String,
    pub count: Figure,
    pub ms: Figure,
    pub queued_ms: Figure,
    pub failed: Figure,
    pub groups: Vec<PerfRepoGroup>,
}

/// One refusal case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

/// Average, 95th percentile and maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfStat {
    pub avg: Figure,
    pub p95: Figure,
    pub max: Figure,
}

/// The memory and CPU of one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfUsage {
    pub ws: String,
    pub samples: i64,
    pub covered_ms: i64,
    pub mem_kb: PerfStat,
    pub cpu: PerfStat,
    pub procs_max: i64,
    pub last_at: i64,
    pub last_mem_kb: Figure,
    pub last_cpu: Figure,
    pub last_procs: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<PerfStat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gpu: Option<Figure>,
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

/// One of Claude's usage limit windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfLimit {
    pub pct: PerfStat,
    pub last_pct: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn_per_hour: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_pct: Option<Figure>,
}

/// Claude's usage limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<PerfLimit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<PerfLimit>,
}

/// One kind of process start and how often it happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSpawnRow {
    pub program: String,
    /// The program's subcommand, where it is a known one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    pub caller: String,
    /// `overbridge`, `check`, `agent` or `other`.
    pub bucket: String,
    pub per_min: Figure,
}

/// Processes started per minute. The series holds one value per bucket, `null` where nothing was recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSpawns {
    pub from: Figure,
    pub to: Figure,
    pub per_min: Vec<Option<Figure>>,
    /// The newest bucket with a record.
    pub now: Figure,
    pub avg: Figure,
    pub peak: Figure,
    /// The most frequent first.
    pub rows: Vec<PerfSpawnRow>,
    /// Only some of overbridge's own spawns were counted.
    #[serde(default)]
    pub sites_only: bool,
    /// Times the kernel dropped events.
    #[serde(default)]
    pub lost: i64,
}

/// The whole machine. A series holds one value per bucket, `null` where no sample falls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfMachine {
    pub samples: i64,
    pub covered_ms: Figure,
    pub pressure_ms: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_stat: Option<PerfStat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_stat: Option<PerfStat>,
    pub mem_used_pct: PerfStat,
    pub swap_used_pct: PerfStat,
    pub mem_avail_min_kb: Figure,
    pub mem_total_kb: Figure,
    pub last_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_cpu: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_load: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_mem_pct: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stall: Option<Figure>,
    pub cpu: Vec<Option<Figure>>,
    pub mem: Vec<Option<Figure>>,
    pub load: Vec<Option<Figure>>,
    pub stall: Vec<Option<Figure>>,
    /// The GPU fields stay away when no GPU could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_stat: Option<PerfStat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gpu: Option<Figure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpu: Vec<Option<Figure>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Figure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thresholds: Vec<PerfThreshold>,
}

wire_enum! {
    PerfGraph {
        Cpu => "cpu",
        Memory => "memory",
        Load => "load",
        Pressure => "pressure",
        Gpu => "gpu",
    }
}

wire_enum! {
    PerfThresholdKind {
        QueuePauses => "queue-pauses",
        ChecksSlow => "checks-slow",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfThreshold {
    pub graph: PerfGraph,
    pub kind: PerfThresholdKind,
    pub at: Figure,
}

/// The operation an error failed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    #[serde(default, skip_serializing_if = "PerfMarks::is_empty")]
    pub marks: PerfMarks,
}

/// The most rows one Perf list carries, so a reply stays under the window's size limit.
pub const MAX_ROWS: usize = 500;

/// `GET /view/perf/<window>`: one window of history. `at` is when the views were computed; `problem` says why they are not current. Rows are in the order the Perf pane shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Perf {
    pub window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub dashboard: PerfDashboard,
    /// The window's CI and token totals by workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_totals: Option<CostBreakdown>,
    pub workspaces: Vec<PerfWorkspace>,
    pub repos: Vec<PerfRepo>,
    pub commands: Vec<PerfCommand>,
    pub denials: Vec<PerfDenial>,
    pub usage: Vec<PerfUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<PerfLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<PerfMachine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawns: Option<PerfSpawns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trends: Option<PerfTrends>,
    pub errors: Vec<PerfError>,
    #[serde(default)]
    pub calls: Vec<PerfCall>,
    /// The controls with a click ever, per screen; absent when the click store could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls: Option<Vec<PerfControl>>,
    /// When `controls` was read (epoch ms), which may be later than the held views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls_at: Option<i64>,
    /// How often the recommended option was picked in the window; absent when nothing was answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picks: Option<PerfPicks>,
    /// obd's own time and resources, and the CLI's; only obd fills it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overbridge: Option<PerfOverbridge>,
}

/// How often one obd route or CLI command ran in the window, and how long it took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTimed {
    pub name: String,
    pub count: i64,
    pub errors: i64,
    pub total_ms: Figure,
    pub avg_ms: Figure,
    /// Absent where only daily totals are kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p50_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p95_ms: Option<Figure>,
    pub max_ms: Figure,
}

/// obd's own process over the window. A series holds one value per bucket, `null` where no sample falls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfDaemon {
    pub samples: i64,
    /// The span of the series, epoch ms.
    pub from: Figure,
    pub to: Figure,
    /// Percent of one core.
    pub cpu: Vec<Option<Figure>>,
    pub rss_bytes: Vec<Option<Figure>>,
    pub cpu_stat: PerfStat,
    pub rss_stat: PerfStat,
    pub last_cpu: Figure,
    pub last_rss_bytes: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_files: Option<i64>,
    pub uptime_ms: Figure,
}

/// What overbridge spends on itself: obd's process, its routes and the CLI's commands. Rows are the most total time first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfOverbridge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon: Option<PerfDaemon>,
    pub requests: Vec<PerfTimed>,
    /// Absent when the call store could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<Vec<PerfTimed>>,
}

/// The answered questions of the window by what was picked, over every skill and per skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPicks {
    pub total: PerfPick,
    pub skills: Vec<PerfPick>,
}

/// One row of [`PerfPicks`]: `noted` is part of `recommended`; `unmarked` and `multi` are outside `rate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPick {
    pub skill: String,
    pub recommended: i64,
    pub noted: i64,
    pub other: i64,
    pub custom: i64,
    pub unmarked: i64,
    pub multi: i64,
    /// Whole percent; none when nothing counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<i64>,
}

/// One control's clicks on one screen: `count` within the window, `last_ms` (epoch ms) ever.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfControl {
    pub id: String,
    pub screen: String,
    pub count: i64,
    pub last_ms: i64,
}

wire_enum! {
    /// What one check adds to its workspace's total.
    PerfTrendMetric {
        Run => "run",
        Queue => "queue",
    }
}

wire_enum! {
    /// What is counted per merged PR.
    PerfPrMetric {
        Runs => "runs",
        Failed => "failed",
        Reruns => "reruns",
    }
}

/// Trends over the window: check totals per ended workspace, and turns per merged PR or ended workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTrends {
    /// The bucket size: `5m`, `1h`, `1d` or `1w`.
    pub bucket: String,
    /// The local date the retained history starts, when the window reaches further back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_start: Option<String>,
    /// Each metric over every repo, then per repo.
    pub series: Vec<PerfTrend>,
    /// Feedback loops: per merged PR, per finished workspace, then per merged PR of each repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<PerfLoopTrend>,
    /// The time to first reach each lifecycle stage, in lifecycle order.
    #[serde(default)]
    pub reach: Vec<PerfTrendReach>,
    /// The cycle times over every repo, then per repo, placed where the PR opened or merged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cycles: Vec<PerfCycleTrend>,
    /// The mean time each ended workspace spent in each stage, over every repo then per repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spent: Vec<PerfSpentTrend>,
    /// Turns per merged PR over every repo then per repo, and per ended workspace.
    #[serde(default)]
    pub turns: Vec<PerfTurnTrend>,
    /// Each per-PR count over every repo, then per repo; none when no PR merged in the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<PerfPrTrend>,
}

/// One per-PR metric's buckets, over every repo or one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPrTrend {
    pub metric: PerfPrMetric,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The mean over every PR merged in the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfPrTrendBucket>,
}

/// The PRs merged in one bucket of local time; no mean or median when none did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfPrTrendBucket {
    pub start_ms: Figure,
    /// Its start in local time: a date, with the time when shorter than a day.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median: Option<Figure>,
    pub count: i64,
}

/// One stage's time from a workspace's first record to its first entry; workspaces that skipped it are left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTrendReach {
    pub stage: String,
    /// The mean over every workspace of the window that entered the stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfTrendBucket>,
}

wire_enum! {
    /// Which span of a workspace's cycle is graphed.
    PerfCycleMetric {
        ToPr => "toPr",
        ToMerge => "toMerge",
        Total => "total",
    }
}

/// One cycle time, over every repo or one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfCycleTrend {
    pub metric: PerfCycleMetric,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The mean over every workspace of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfTrendBucket>,
}

/// One stage's time in the workspaces that ended, over every repo or one; a workspace that skipped it counts as none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSpentTrend {
    pub stage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfTrendBucket>,
}

wire_enum! {
    /// What a loop average is taken over.
    PerfLoopPer {
        Pr => "pr",
        Workspace => "workspace",
    }
}

/// The average feedback loops of one kind of thing, over every repo or one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfLoopTrend {
    pub per: PerfLoopPer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub mean: Figure,
    pub count: i64,
    pub buckets: Vec<PerfLoopBucket>,
}

/// What merged or finished in one bucket of local time; no mean when nothing did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfLoopBucket {
    pub start_ms: Figure,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<Figure>,
    pub count: i64,
    /// The mean of each fix stage: check, review, CI, AI and human fixes.
    pub by_kind: Vec<Figure>,
}

wire_enum! {
    /// What one point of a turns series counts.
    PerfTurnsPer {
        Pr => "pr",
        Workspace => "workspace",
    }
}

/// Turns per merged PR or ended workspace, bucket by bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTurnTrend {
    pub per: PerfTurnsPer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The mean over every PR or workspace of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfTurnBucket>,
}

/// The PRs merged or workspaces ended in one bucket of local time; no mean or median when none were.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTurnBucket {
    pub start_ms: Figure,
    /// Its start in local time: a date, with the time when shorter than a day.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median: Option<Figure>,
    pub count: i64,
}

/// One metric's buckets, over every repo or one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTrend {
    pub metric: PerfTrendMetric,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// The mean over every workspace of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<Figure>,
    pub count: i64,
    pub buckets: Vec<PerfTrendBucket>,
}

/// The workspaces that ended in one bucket of local time; no mean or median when none did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfTrendBucket {
    pub start_ms: Figure,
    /// Its start in local time: a date, with the time when shorter than a day.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ms: Option<Figure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_ms: Option<Figure>,
    pub count: i64,
}

/// A process and the processes it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfProc {
    pub pid: i64,
    pub comm: String,
    pub label: String,
    pub cpu_pct: Figure,
    pub rss_kb: Figure,
    #[serde(default)]
    pub elapsed_seconds: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_pct: Option<Figure>,
    pub children: Vec<Self>,
}

/// A running subagent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfSubagent {
    pub id: String,
    pub kind: String,
}

/// One workspace's (or stray session's) processes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfProcGroup {
    pub name: String,
    pub kind: ProcKind,
    pub urgent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub procs: i64,
    pub cpu_pct: Figure,
    pub rss_kb: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_pct: Option<Figure>,
    pub roots: Vec<PerfProc>,
    pub subagents: Vec<PerfSubagent>,
    /// A workspace's recent samples, oldest first, ending with this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<PerfProcPoint>,
}

/// One past sample of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PerfProcPoint {
    pub cpu_pct: Figure,
    pub rss_kb: Figure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_pct: Option<Figure>,
}

/// `GET /view/procs`: the latest process sample, taken `at`; absent before the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Procs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub groups: Vec<PerfProcGroup>,
}
