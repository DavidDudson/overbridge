//! Token, context and machine-sample records.

use serde::{Deserialize, Serialize};
use serde_json::Number;
use std::collections::BTreeMap;

use crate::extra::Extra;

open_enum! {
    /// Where a context load came from.
    LoadKind {
        Memory => "memory",
        Nested => "nested",
        Skills => "skills",
        Mcp => "mcp",
        Agents => "agents",
        Hook => "hook",
        Session => "session",
    }
}

/// Token counts, summed over some API calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TokenTotals {
    pub input: u64,
    pub output: u64,
    pub cache_create: u64,
    pub cache_create1h: u64,
    pub cache_read: u64,
    pub thinking: u64,
    pub calls: u64,
    pub web_search: u64,
    pub web_fetch: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A compaction the transcript records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CompactionNote {
    /// `auto` or `manual`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// Context tokens before the compaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
    /// Context size of the first main-thread call after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What one turn's new transcript lines add up to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TurnUsage {
    pub input: u64,
    pub output: u64,
    pub cache_create: u64,
    pub cache_create1h: u64,
    pub cache_read: u64,
    pub thinking: u64,
    pub calls: u64,
    pub web_search: u64,
    pub web_fetch: u64,
    /// Calls by model name.
    pub models: BTreeMap<String, u64>,
    /// Context size of the main thread's last call, and its largest.
    pub last_context: u64,
    pub peak_context: u64,
    /// Calls made by subagents, a part of `calls`.
    pub sidechain_calls: u64,
    /// The totals per model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_model: Option<BTreeMap<String, TokenTotals>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compactions: Option<Vec<CompactionNote>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What one turn cost in tokens, written right after the turn's `Stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageRecord {
    /// Epoch ms: the `Stop` it belongs to.
    pub at: u64,
    #[serde(flatten)]
    pub usage: TurnUsage,
}

/// One tool call's place in the context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContextCall {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Context size of the call that asked for it.
    pub before: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Context a harness addition put in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContextLoad {
    pub kind: LoadKind,
    pub src: String,
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What one turn's transcript lines did to the context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u64>,
    pub end: u64,
    /// `end - start`: negative when a compaction shrank it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    pub calls: Vec<ContextCall>,
    pub loads: Vec<ContextLoad>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Where one turn's context growth came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContextRecord {
    /// Epoch ms: the `Stop` it belongs to.
    pub at: u64,
    #[serde(flatten)]
    pub context: TurnContext,
}

/// What one subagent cost in tokens, written right after its `SubagentStop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SubagentRecord {
    pub at: u64,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atype: Option<String>,
    pub usage: TurnUsage,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A process group's resource use at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct UsageSampleRecord {
    pub at: u64,
    /// Resident memory of every process of the group, kB.
    pub rss_kb: u64,
    /// CPU share over the last interval, percent of one core.
    pub cpu: Number,
    pub procs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The whole machine at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct MachineSampleRecord {
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load1: Option<Number>,
    pub mem_used_percent: Number,
    pub mem_avail_kb: u64,
    pub mem_total_kb: u64,
    pub swap_used_percent: Number,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi_memory: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi_cpu: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi_io: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Number>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One program's starts in a spawns record. Never an argument: `word` is a known subcommand or absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SpawnCount {
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    pub caller: String,
    /// `overbridge`, `check`, `agent` or `other`.
    pub bucket: String,
    pub count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The processes started since the writer's last record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SpawnsRecord {
    pub at: u64,
    /// `kernel` for every process on the machine, `sites` for only some of overbridge's own spawns.
    pub source: String,
    /// Times the kernel dropped events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<u64>,
    pub rows: Vec<SpawnCount>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One usage-limit window as Claude's statusline reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LimitPoint {
    /// Percent of the window's limit used.
    pub pct: Number,
    /// When the window resets, epoch seconds.
    pub resets_at: Number,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Claude's usage limits at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LimitSampleRecord {
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<LimitPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<LimitPoint>,
    #[serde(flatten)]
    pub extra: Extra,
}
