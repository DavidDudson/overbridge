//! Check, stage, reclaim, denial, audit, request, hook, job and engine-error records.

use crate::gui::TaskCounts;
use serde::{Deserialize, Serialize};
use serde_json::Number;
use std::collections::BTreeMap;

use crate::extra::Extra;

use super::claude::CommandClass;
use crate::extra::nullable;

open_enum! {
    /// Who refused a tool call.
    DenialSource { Guard => "guard", Classifier => "classifier", Permission => "permission", User => "user" }
}

open_enum! {
    /// Why a failed check failed. A category only, never output text.
    FailReason {
        Compile => "compile",
        Test => "test",
        Lint => "lint",
        Budget => "budget",
        Environment => "environment",
        Empty => "empty",
        Unknown => "unknown",
    }
}

open_enum! {
    /// An audited privileged command.
    AuditAction {
        RepoUnlock => "repo-unlock",
        PrReply => "pr-reply",
        PrResolve => "pr-resolve",
        PrReceipts => "pr-receipts",
        ScratchTree => "scratch-tree",
        ScratchRemove => "scratch-remove",
        OverrideSet => "override-set",
        OverrideReset => "override-reset",
    }
}

open_enum! {
    /// The hooks whose runs are timed.
    HookName { Guard => "guard", Hook => "hook", AgentGate => "agent-gate" }
}

open_enum! {
    /// How a hook run ended.
    HookOutcome { Ok => "ok", Block => "block", Error => "error", Timeout => "timeout" }
}

open_enum! {
    /// Which implementation ran the hook.
    HookImpl { Ts => "ts", Rust => "rust" }
}

open_enum! {
    /// The door a call came in by.
    CallSurface { Cli => "cli", Mcp => "mcp", Action => "action" }
}

open_enum! {
    /// Who made a call, as far as the process can tell.
    CallCaller {
        Agent => "agent",
        Human => "human",
        Tui => "tui",
        Gui => "gui",
        Daemon => "daemon",
        Script => "script",
    }
}

open_enum! {
    /// Which implementation answered a CLI call.
    CallRoute { Rust => "rust", Ts => "ts" }
}

open_enum! {
    /// How a call ended; a call whose exit is not known has none.
    CallOutcome { Ok => "ok", Error => "error", Timeout => "timeout" }
}

open_enum! {
    /// How a periodic server pass ended.
    JobOutcome { Ok => "ok", Error => "error", Timeout => "timeout", Skipped => "skipped" }
}

/// Nx task cache results of a check run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct NxStats {
    pub hit: u64,
    pub miss: u64,
    pub replay: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Test and lint counts a check's tool printed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CheckCounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<u64>,
    /// The duration the tool says it took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_ms: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

open_enum! {
    /// What asked `overbridge check` to run its command.
    CheckRunMode {
        Single => "single",
        Changed => "changed",
        PreCommit => "pre-commit",
        GraphBuild => "graph-build",
    }
}

/// One `overbridge check` run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CheckRecord {
    /// Epoch ms when the run ended.
    pub at: u64,
    pub repo: String,
    pub command: String,
    /// The whole command line, secrets blanked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub cls: CommandClass,
    /// Which classifier set `cls` ([`CLASSIFIER`]); unset on a record from before there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier: Option<u8>,
    pub queued_ms: Number,
    /// `queued_ms` split by what held the run back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_ms: Option<BTreeMap<String, Number>>,
    /// The `queue` part of `waits_ms` split by what held the head ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ms: Option<BTreeMap<String, Number>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy: Option<bool>,
    pub run_ms: Number,
    pub exit: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_s: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nx: Option<NxStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_bytes: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_ms: Option<Number>,
    /// Set on a run that failed; absent on a pass and on records from before reasons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<FailReason>,
    /// How many tests failed, when the output said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_tests: Option<Number>,
    /// The git tree of the worktree the command ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// The folder of the worktree it ran in; none at the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// The program and subcommand the check ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Cargo packages, Nx projects or spec files it named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<CheckCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CheckRunMode>,
    /// Run by a holder after the asking call gave up waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<bool>,
    /// The 1-minute load when the command started, in percent of the cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_percent: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The category of a turn that ended. A later line with the same `startedAt` replaces an earlier one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TurnRecord {
    /// Epoch ms when the agent stopped.
    pub at: u64,
    /// Epoch ms when the turn started.
    pub started_at: u64,
    pub category: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The version of the check classifier a record's `cls` comes from.
pub const CLASSIFIER: u8 = 1;

/// How an `overbridge check` was answered without running its command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ReuseOutcome {
    /// A pass on the same content.
    Reused,
    /// A failure on the same content, printed again.
    Replayed,
}

/// One `overbridge check` answered from the pass or failure store; a run is a `check` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CheckReuseRecord {
    pub at: u64,
    pub repo: String,
    pub command: String,
    /// The whole command line, secrets blanked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub cls: CommandClass,
    /// Which classifier set `cls` ([`CLASSIFIER`]); unset on a record from before there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier: Option<u8>,
    pub outcome: ReuseOutcome,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A workspace's task counts changed. Counts only: a title or note never enters history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksRecord {
    pub at: u64,
    pub counts: TaskCounts,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The workspace's progress bar moved to another stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StageRecord {
    pub at: u64,
    pub stage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The reclaimer force-stopped this workspace's build or test processes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ReclaimRecord {
    pub at: u64,
    /// `cpu` or `memory`.
    pub reason: String,
    pub cpu_percent: Number,
    pub mem_percent: Number,
    pub procs: u64,
    pub killed: Vec<String>,
    pub told: bool,
    /// What the machine-level loop did; unset is a per-workspace kill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slept_ms: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A tool call was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DenialRecord {
    pub at: u64,
    pub source: DenialSource,
    pub tool: String,
    pub rule: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cls: Option<CommandClass>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One run of an audited command, allowed or refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AuditRecord {
    pub at: u64,
    pub action: AuditAction,
    pub target: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A request an agent made: who decided it and how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RequestHistoryRecord {
    pub at: u64,
    /// `approved`, `denied`, `ran` or `refused`.
    pub event: String,
    pub program: String,
    /// `once`, `workspace` or `allowed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    pub tainted: bool,
    /// The exit code of a `ran` request: `null` when it was killed.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "nullable")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<i64>"))]
    pub exit: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One run of an overbridge hook process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HookRecord {
    /// Epoch ms when the process finished.
    pub at: u64,
    pub hook: HookName,
    /// Claude's event name; empty when the payload could not be read.
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Process start to exit.
    pub ms: Number,
    /// Process start to the hook's main.
    pub boot: Number,
    pub stages: BTreeMap<String, Number>,
    pub outcome: HookOutcome,
    /// The implementation that ran it; a record written before the field existed was the TypeScript one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "impl")]
    pub impl_: Option<HookImpl>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One call of an overbridge command: its shape (command words and flag names, never a value), who made it and how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CallRecord {
    /// Epoch ms when the call finished.
    pub at: u64,
    /// Start to finish.
    pub ms: Number,
    pub surface: CallSurface,
    pub caller: CallCaller,
    /// The workspace the caller is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    /// The command words that name a command or tool (`["pr", "context"]`), never a value.
    pub cmd: Vec<String>,
    /// The names of the flags given, without a value.
    pub flags: Vec<String>,
    /// How many words the call had.
    pub argc: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<CallRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<CallOutcome>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One run (or skipped tick) of a periodic server pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub at: u64,
    pub job: String,
    pub ms: Number,
    pub outcome: JobOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gh: Option<u64>,
    /// The implementation that ran the pass; a record written before the field existed was the TypeScript one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "impl")]
    pub impl_: Option<HookImpl>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The operation that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EngineErrorOp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "nullable")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<i64>"))]
    pub exit: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// An internal error the engine caught or crashed on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EngineErrorRecord {
    pub at: u64,
    pub fp: String,
    pub component: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    pub count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<EngineErrorOp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fatal: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}
