//! The history records the perf views fold, as written to `<meta>/history`.
//!
//! Every field a view reads is typed; an unknown field is ignored. A line of an unknown `kind`, or without a numeric `at`, is not a record
//! (`store::read_all` drops it).

use std::collections::{BTreeMap, HashSet};

use ob_proto::gui::TaskCounts;
use serde::Deserialize;

use crate::ordered::Ordered;
use serde_json::Value;

/// What one turn's (or one subagent's) API calls used.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Tokens {
    pub input: f64,
    pub output: f64,
    #[serde(rename = "cacheCreate")]
    pub cache_create: f64,
    #[serde(rename = "cacheCreate1h")]
    pub cache_create_1h: f64,
    #[serde(rename = "cacheRead")]
    pub cache_read: f64,
    pub thinking: f64,
    pub calls: f64,
    #[serde(rename = "webSearch")]
    pub web_search: f64,
    #[serde(rename = "webFetch")]
    pub web_fetch: f64,
}

/// A compaction the transcript records.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CompactionNote {
    pub trigger: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
}

/// Tokens of a turn (the `usage` record) or of a subagent (`SubagentRecord.usage`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Usage {
    #[serde(flatten)]
    pub tokens: Tokens,
    /// Calls by model name, in the order they were first seen.
    pub models: Ordered<f64>,
    #[serde(rename = "lastContext")]
    pub last_context: f64,
    #[serde(rename = "peakContext")]
    pub peak_context: f64,
    #[serde(rename = "sidechainCalls")]
    pub sidechain_calls: f64,
    #[serde(rename = "byModel")]
    pub by_model: Option<Ordered<Tokens>>,
    pub compactions: Option<Vec<CompactionNote>>,
    pub session: Option<String>,
}

/// A script's profile on a `PreToolUse`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Script {
    pub interp: String,
    pub bytes: f64,
    pub imports: Vec<String>,
    pub reads: f64,
    pub writes: f64,
    pub json: Option<bool>,
}

/// A Claude hook event.
#[derive(Debug, Clone, Deserialize)]
pub struct Claude {
    pub at: f64,
    pub event: String,
    pub tool: Option<String>,
    pub id: Option<String>,
    pub cls: Option<String>,
    pub label: Option<String>,
    pub pattern: Option<String>,
    pub segs: Option<f64>,
    pub pipes: Option<f64>,
    pub script: Option<Script>,
    pub out: Option<f64>,
    pub err: Option<f64>,
    pub lines: Option<f64>,
    pub fail: Option<String>,
    pub session: Option<String>,
    pub ntype: Option<String>,
    pub source: Option<String>,
    pub trigger: Option<String>,
    pub chars: Option<f64>,
    pub auto: Option<bool>,
    pub agent: Option<String>,
    pub atype: Option<String>,
}

/// A check's queue wait split by cause. Held as read: the keys are the wait causes.
pub type Waits = Ordered<f64>;

/// An `overbridge check` run.
#[derive(Debug, Clone, Deserialize)]
pub struct Check {
    pub at: f64,
    pub repo: String,
    pub command: String,
    pub full: Option<String>,
    pub group: Option<String>,
    pub cls: String,
    #[serde(rename = "queuedMs")]
    pub queued_ms: f64,
    #[serde(rename = "waitsMs")]
    pub waits_ms: Option<Waits>,
    pub heavy: Option<bool>,
    #[serde(rename = "runMs")]
    pub run_ms: f64,
    pub exit: f64,
    pub killed: Option<bool>,
    #[serde(rename = "limitS")]
    pub limit_s: Option<f64>,
    pub nx: Option<Nx>,
}

/// A check answered from the pass or failure store.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckReuse {
    pub at: f64,
    pub command: String,
    /// `reused` (a pass) or `replayed` (a failure).
    pub outcome: String,
}

/// Nx cache results of a check run.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Nx {
    pub hit: f64,
    pub miss: f64,
    pub replay: f64,
    #[serde(rename = "startupMs")]
    pub startup_ms: Option<f64>,
    pub daemon: Option<bool>,
}

/// What a turn cost, written after its `Stop`.
#[derive(Debug, Clone, Deserialize)]
pub struct UsageRec {
    pub at: f64,
    #[serde(flatten)]
    pub usage: Usage,
}

/// One tool call's place in the context.
#[derive(Debug, Clone, Deserialize)]
pub struct ContextCall {
    pub id: String,
    pub tool: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub added: Option<f64>,
}

/// Context a harness addition put in.
#[derive(Debug, Clone, Deserialize)]
pub struct ContextLoad {
    pub kind: String,
    pub src: String,
    pub tokens: f64,
    pub call: Option<String>,
}

/// Where a turn's context growth came from.
#[derive(Debug, Clone, Deserialize)]
pub struct Context {
    pub at: f64,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub added: Option<f64>,
    #[serde(default)]
    pub calls: Vec<ContextCall>,
    #[serde(default)]
    pub loads: Vec<ContextLoad>,
}

impl Claude {
    /// A `SubagentStop` that no run stands behind: no type, no start and no usage record. It is not counted.
    pub(crate) fn is_phantom_stop(&self, started: bool, measured: &HashSet<&str>) -> bool {
        !started
            && self.atype.as_deref().is_none_or(str::is_empty)
            && self
                .agent
                .as_deref()
                .is_none_or(|agent| !measured.contains(agent))
    }
}

/// The agents that have a usage record.
pub(crate) fn measured_agents<'a>(records: &[&'a Record]) -> HashSet<&'a str> {
    records
        .iter()
        .filter_map(|rec| {
            if let Record::Subagent(sub) = *rec {
                Some(sub.agent.as_str())
            } else {
                None
            }
        })
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Subagent {
    pub at: f64,
    pub agent: String,
    pub atype: Option<String>,
    pub usage: Usage,
}

/// Findings by severity.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Severity {
    #[serde(rename = "changeRequested")]
    pub change_requested: f64,
    pub nit: f64,
    pub future: f64,
}

/// One finding as history keeps it.
#[derive(Debug, Clone, Deserialize)]
pub struct Finding {
    pub id: String,
    pub severity: String,
    pub category: String,
    pub file: String,
    pub line: f64,
    pub summary: String,
    pub outcome: String,
}

/// What one reviewer of a panel reported.
#[derive(Debug, Clone, Deserialize)]
pub struct Reviewer {
    pub name: String,
    #[serde(rename = "inScope")]
    pub in_scope: bool,
    pub found: Severity,
    pub kept: Severity,
    pub status: Option<String>,
    pub reason: Option<String>,
    #[serde(rename = "startedAt")]
    pub started_at: Option<f64>,
    #[serde(rename = "endedAt")]
    pub ended_at: Option<f64>,
    pub ms: Option<f64>,
    #[serde(rename = "queueMs")]
    pub queue_ms: Option<f64>,
    pub effort: Option<String>,
    pub model: Option<String>,
    pub tokens: Option<f64>,
    #[serde(rename = "costUsd")]
    pub cost_usd: Option<f64>,
    pub findings: Option<Vec<Finding>>,
}

/// Why a persona was left out.
#[derive(Debug, Clone, Deserialize)]
pub struct SkippedWhy {
    pub name: String,
    pub reason: String,
}

/// One mob-review panel, as read (the typed fields; `Review` adds the order the line wrote its keys in).
#[derive(Debug, Clone, Deserialize)]
pub struct ReviewFields {
    pub at: f64,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub tree: Option<String>,
    pub pr: Option<f64>,
    pub lines: Option<f64>,
    #[serde(default)]
    pub own: bool,
    #[serde(default)]
    pub reviewers: Vec<Reviewer>,
    #[serde(default)]
    pub skipped: Vec<String>,
    pub run: Option<String>,
    pub base: Option<String>,
    pub trigger: Option<String>,
    #[serde(rename = "startedAt")]
    pub started_at: Option<f64>,
    #[serde(rename = "wallMs")]
    pub wall_ms: Option<f64>,
    pub status: Option<String>,
    #[serde(rename = "skippedWhy")]
    pub skipped_why: Option<Vec<SkippedWhy>>,
    #[serde(rename = "codeReview")]
    pub code_review: Option<bool>,
    pub panel: Option<String>,
    #[serde(rename = "costUsd")]
    pub cost_usd: Option<f64>,
    pub derived: Option<bool>,
}

/// A review line: its typed fields (reached through `Deref`) and its keys in the order the line wrote them, so a view can
/// serialise the record back the way `JSON.stringify` of the parsed line would.
#[derive(Debug, Clone)]
pub struct Review {
    /// The typed fields.
    pub fields: ReviewFields,
    /// Every key of the line, in file order.
    pub keys: Vec<String>,
}

impl std::ops::Deref for Review {
    type Target = ReviewFields;

    fn deref(&self) -> &ReviewFields {
        &self.fields
    }
}

impl<'de> Deserialize<'de> for Review {
    fn deserialize<De: serde::Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        let value = Value::deserialize(deserializer)?;
        let keys = value
            .as_object()
            .map_or_else(Vec::new, |map| map.keys().cloned().collect());
        let fields = ReviewFields::deserialize(&value).map_err(serde::de::Error::custom)?;
        Ok(Self { fields, keys })
    }
}

/// One outcome of a finding.
#[derive(Debug, Clone, Deserialize)]
pub struct Outcome {
    pub id: String,
    pub outcome: String,
}

/// `ReviewOutcomeRecord`.
#[derive(Debug, Clone, Deserialize)]
pub struct ReviewOutcome {
    pub at: f64,
    pub run: String,
    #[serde(default)]
    pub outcomes: Vec<Outcome>,
    pub inferred: Option<bool>,
}

/// `StageRecord`: the workspace's progress bar moved.
#[derive(Debug, Clone, Deserialize)]
pub struct Stage {
    pub at: f64,
    pub stage: String,
    pub cell: Option<String>,
    pub from: Option<String>,
}

/// The workspace's task counts changed.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Tasks {
    pub at: f64,
    pub counts: TaskCounts,
}

/// The reclaimer (or the machine loop) acted on this workspace's processes.
#[derive(Debug, Clone, Deserialize)]
pub struct Reclaim {
    pub at: f64,
    pub reason: String,
    #[serde(rename = "cpuPercent", default)]
    pub cpu_percent: f64,
    #[serde(rename = "memPercent", default)]
    pub mem_percent: f64,
    #[serde(default)]
    pub procs: f64,
    #[serde(default)]
    pub killed: Vec<String>,
    #[serde(default)]
    pub told: bool,
    pub action: Option<String>,
    pub command: Option<String>,
    #[serde(rename = "sleptMs")]
    pub slept_ms: Option<f64>,
}

/// A refused tool call.
#[derive(Debug, Clone, Deserialize)]
pub struct Denial {
    pub at: f64,
    pub source: String,
    pub tool: String,
    pub rule: String,
    pub reason: String,
    pub cls: Option<String>,
}

/// A request record, read for `at` only by the perf views.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Request {
    pub at: f64,
}

/// `EngineErrorRecord`.
#[derive(Debug, Clone, Deserialize)]
pub struct EngineError {
    pub at: f64,
    pub fp: String,
    pub component: String,
    pub message: String,
    pub frame: Option<String>,
    pub stack: Option<String>,
    #[serde(default)]
    pub count: f64,
    pub ws: Option<String>,
    pub op: Option<Value>,
    pub build: Option<String>,
    pub fatal: Option<bool>,
}

/// `UsageSampleRecord`: one workspace's processes at one moment.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct UsageSample {
    pub at: f64,
    #[serde(rename = "rssKb")]
    pub rss_kb: f64,
    pub cpu: f64,
    pub procs: f64,
}

/// `MachineSampleRecord`: the whole machine at one moment.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct MachineSample {
    pub at: f64,
    pub cpu: Option<f64>,
    pub load1: Option<f64>,
    #[serde(rename = "memUsedPercent")]
    pub mem_used_percent: f64,
    #[serde(rename = "memAvailKb")]
    pub mem_avail_kb: f64,
    #[serde(rename = "memTotalKb")]
    pub mem_total_kb: f64,
    #[serde(rename = "swapUsedPercent")]
    pub swap_used_percent: f64,
    #[serde(rename = "psiMemory")]
    pub psi_memory: Option<f64>,
    #[serde(rename = "psiCpu")]
    pub psi_cpu: Option<f64>,
    #[serde(rename = "psiIo")]
    pub psi_io: Option<f64>,
}

/// One usage-limit window as the statusline reported it.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LimitPoint {
    pub pct: f64,
    #[serde(rename = "resetsAt")]
    pub resets_at: f64,
}

/// `LimitSampleRecord`: Claude's usage limits at one moment.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LimitSample {
    pub at: f64,
    #[serde(rename = "fiveHour")]
    pub five_hour: Option<LimitPoint>,
    pub weekly: Option<LimitPoint>,
}

/// A record kind the perf views fold nothing from, kept so the line still counts as a record (and sorts).
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Other {
    pub at: f64,
}

/// One run (or skipped tick) of a periodic server pass, from the job history.
#[derive(Debug, Clone, Deserialize)]
pub struct JobRun {
    pub at: f64,
    #[serde(default)]
    pub job: String,
    #[serde(default)]
    pub ms: f64,
    #[serde(default)]
    pub outcome: String,
    #[serde(rename = "cpuMs")]
    pub cpu_ms: Option<f64>,
    pub children: Option<f64>,
    pub gh: Option<f64>,
    /// The implementation that ran the pass; a record without it is from the TypeScript one.
    #[serde(rename = "impl")]
    pub imp: Option<String>,
}

/// One history record.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum Record {
    #[serde(rename = "claude")]
    Claude(Claude),
    #[serde(rename = "check")]
    Check(Check),
    #[serde(rename = "check-reuse")]
    CheckReuse(CheckReuse),
    #[serde(rename = "usage")]
    Usage(UsageRec),
    #[serde(rename = "context")]
    Context(Context),
    #[serde(rename = "subagent")]
    Subagent(Subagent),
    #[serde(rename = "review")]
    Review(Review),
    #[serde(rename = "review-outcome")]
    ReviewOutcome(ReviewOutcome),
    #[serde(rename = "stage")]
    Stage(Stage),
    #[serde(rename = "tasks")]
    Tasks(Tasks),
    #[serde(rename = "reclaim")]
    Reclaim(Reclaim),
    #[serde(rename = "denial")]
    Denial(Denial),
    #[serde(rename = "audit")]
    Audit(Other),
    #[serde(rename = "request")]
    Request(Request),
    #[serde(rename = "hook")]
    Hook(Other),
    #[serde(rename = "job")]
    Job(JobRun),
    #[serde(rename = "engine-error")]
    EngineError(EngineError),
    #[serde(rename = "usage-sample")]
    UsageSample(UsageSample),
    #[serde(rename = "machine-sample")]
    MachineSample(MachineSample),
    #[serde(rename = "limit-sample")]
    LimitSample(LimitSample),
}

impl Record {
    /// Epoch ms the record was written.
    #[must_use]
    pub const fn at(&self) -> f64 {
        match self {
            Self::Claude(row) => row.at,
            Self::Check(row) => row.at,
            Self::CheckReuse(row) => row.at,
            Self::Usage(row) => row.at,
            Self::Context(row) => row.at,
            Self::Subagent(row) => row.at,
            Self::Review(row) => row.fields.at,
            Self::ReviewOutcome(row) => row.at,
            Self::Stage(row) => row.at,
            Self::Tasks(row) => row.at,
            Self::Reclaim(row) => row.at,
            Self::Denial(row) => row.at,
            Self::Audit(row) | Self::Hook(row) => row.at,
            Self::Job(row) => row.at,
            Self::Request(row) => row.at,
            Self::EngineError(row) => row.at,
            Self::UsageSample(row) => row.at,
            Self::MachineSample(row) => row.at,
            Self::LimitSample(row) => row.at,
        }
    }
}

/// Records by workspace key, for the stores read in one pass.
pub type ByKey = BTreeMap<String, Vec<Record>>;

/// One workspace's records, borrowed from what was read.
#[derive(Debug, Clone)]
pub struct WsRecords<'a> {
    pub ws: &'a str,
    pub records: Vec<&'a Record>,
}

/// One workspace's records in a window with its links snapshot (JSON), when it has one.
#[derive(Debug, Clone)]
pub struct Linked<'a> {
    pub ws: &'a str,
    pub records: &'a [&'a Record],
    pub links: Option<&'a Value>,
}
