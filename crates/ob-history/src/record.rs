//! The history records the perf views fold, as written to `<meta>/history`.
//!
//! Every field a view reads is typed; an unknown field is ignored. A line of an unknown `kind`, or without a numeric `at`, is not a record
//! (`store::read_all` drops it).

use crate::legacy_words::RECORDED;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ob_shellview::check_kind;
use serde::Deserialize;

use crate::lean::Interner;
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

/// A string of a hook event, shared between the records that repeat it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Text(Arc<str>);

impl Text {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// arch-allow(deref-newtype): stands in for the `String` these fields were, so views keep `as_deref` and `&str` reads
impl std::ops::Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        *self.0 == *other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        *self.0 == **other
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<De: serde::Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        String::deserialize(deserializer).map(|text| Self(text.into()))
    }
}

/// A Claude hook event. The fields most events lack sit in [`Rare`], reached through `Deref`, so a held record stays small.
#[derive(Debug, Clone, Deserialize)]
#[serde(from = "ClaudeLine")]
pub struct Claude {
    pub at: f64,
    pub event: Text,
    pub tool: Option<Text>,
    pub id: Option<Text>,
    pub cls: Option<Text>,
    pub label: Option<Text>,
    pub pattern: Option<Text>,
    pub segs: Option<f64>,
    pub pipes: Option<f64>,
    pub out: Option<f64>,
    pub err: Option<f64>,
    pub lines: Option<f64>,
    pub session: Option<Text>,
    pub agent: Option<Text>,
    pub atype: Option<Text>,
    pub rare: Option<Box<Rare>>,
}

/// The fields of a [`Claude`] event that few events carry.
#[derive(Debug, Clone)]
pub struct Rare {
    pub script: Option<Box<Script>>,
    pub fail: Option<Text>,
    pub ntype: Option<Text>,
    pub source: Option<Text>,
    pub trigger: Option<Text>,
    pub chars: Option<f64>,
    pub auto: Option<bool>,
}

impl Rare {
    const NONE: &'static Self = &Self {
        script: None,
        fail: None,
        ntype: None,
        source: None,
        trigger: None,
        chars: None,
        auto: None,
    };

    const fn is_none(&self) -> bool {
        self.script.is_none()
            && self.fail.is_none()
            && self.ntype.is_none()
            && self.source.is_none()
            && self.trigger.is_none()
            && self.chars.is_none()
            && self.auto.is_none()
    }
}

impl std::ops::Deref for Claude {
    type Target = Rare;

    fn deref(&self) -> &Rare {
        self.rare.as_deref().unwrap_or(Rare::NONE)
    }
}

/// A [`Claude`] event as its line writes it.
#[derive(Deserialize)]
struct ClaudeLine {
    at: f64,
    event: Text,
    tool: Option<Text>,
    id: Option<Text>,
    cls: Option<Text>,
    label: Option<Text>,
    pattern: Option<Text>,
    segs: Option<f64>,
    pipes: Option<f64>,
    script: Option<Box<Script>>,
    out: Option<f64>,
    err: Option<f64>,
    lines: Option<f64>,
    fail: Option<Text>,
    session: Option<Text>,
    ntype: Option<Text>,
    source: Option<Text>,
    trigger: Option<Text>,
    chars: Option<f64>,
    auto: Option<bool>,
    agent: Option<Text>,
    atype: Option<Text>,
}

impl From<ClaudeLine> for Claude {
    fn from(line: ClaudeLine) -> Self {
        let rare = Rare {
            script: line.script,
            fail: line.fail,
            ntype: line.ntype,
            source: line.source,
            trigger: line.trigger,
            chars: line.chars,
            auto: line.auto,
        };
        Self {
            at: line.at,
            event: line.event,
            tool: line.tool,
            id: line.id,
            cls: line.cls,
            label: line.label,
            pattern: line.pattern,
            segs: line.segs,
            pipes: line.pipes,
            out: line.out,
            err: line.err,
            lines: line.lines,
            session: line.session,
            agent: line.agent,
            atype: line.atype,
            rare: (!rare.is_none()).then(|| Box::new(rare)),
        }
    }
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
    #[serde(rename = "headMs")]
    pub head_ms: Option<Box<Waits>>,
    pub heavy: Option<bool>,
    #[serde(rename = "runMs")]
    pub run_ms: f64,
    pub exit: f64,
    pub killed: Option<bool>,
    #[serde(rename = "limitS")]
    pub limit_s: Option<f64>,
    pub nx: Option<Nx>,
    /// Which classifier set `cls`; a record without it is classified from `full` as it is read.
    pub classifier: Option<u8>,
    pub reason: Option<Box<str>>,
    #[serde(rename = "failedTests")]
    pub failed_tests: Option<u32>,
    pub tree: Option<String>,
    pub dir: Option<String>,
    pub mode: Option<String>,
    pub detached: Option<bool>,
    #[serde(rename = "loadPercent")]
    pub load_percent: Option<u32>,
}

/// The category of a turn that ended.
#[derive(Debug, Clone, Deserialize)]
pub struct TurnCategory {
    /// Epoch ms the turn ended.
    pub at: f64,
    #[serde(rename = "startedAt")]
    pub started_at: f64,
    pub category: String,
}

/// How many distinct commands [`class_of`] keeps before starting over.
const CLASS_MEMO: usize = 4096;

/// The class of an old record's command, parsed once per distinct line.
fn class_of(command: &str) -> &'static str {
    thread_local! {
        static SEEN: RefCell<HashMap<String, &'static str>> = RefCell::default();
    }

    SEEN.with_borrow_mut(|seen| {
        if let Some(class) = seen.get(command) {
            return *class;
        }
        if seen.len() >= CLASS_MEMO {
            seen.clear();
        }

        let class = check_kind(command, &[], RECORDED).name();

        seen.insert(command.to_owned(), class);
        class
    })
}

/// Reads a check run, classifying one written before there was a classifier.
fn classified<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Box<Check>, D::Error> {
    let mut check = Box::<Check>::deserialize(input)?;

    if check.classifier.is_none()
        && let Some(full) = &check.full
    {
        class_of(full).clone_into(&mut check.cls);
    }

    Ok(check)
}

/// A check answered from the pass or failure store.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckReuse {
    pub at: f64,
    #[serde(default)]
    pub repo: String,
    pub command: String,
    pub full: Option<String>,
    pub group: Option<String>,
    #[serde(default)]
    pub cls: String,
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
    /// This event with every string that repeats across events taken from `strings`; an `id` rarely repeats.
    pub(crate) fn shared(mut self, strings: &mut Interner) -> Self {
        let mut share = |text: &mut Text| text.0 = strings.intern(&text.0);
        share(&mut self.event);
        [
            &mut self.tool,
            &mut self.cls,
            &mut self.label,
            &mut self.pattern,
            &mut self.session,
            &mut self.agent,
            &mut self.atype,
        ]
        .into_iter()
        .flatten()
        .for_each(&mut share);
        if let Some(rare) = &mut self.rare {
            [
                &mut rare.fail,
                &mut rare.ntype,
                &mut rare.source,
                &mut rare.trigger,
            ]
            .into_iter()
            .flatten()
            .for_each(&mut share);
        }
        self
    }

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

/// The workspace was removed; a later record under its name is a new workspace.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Removed {
    pub at: f64,
}

/// The workspace's task counts changed. No view reads the counts.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Tasks {
    pub at: f64,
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
    pub gpu: Option<f64>,
}

/// One program's starts in a [`Spawns`] record.
#[derive(Debug, Clone, Deserialize)]
pub struct SpawnCount {
    pub program: String,
    pub word: Option<String>,
    pub caller: String,
    pub bucket: String,
    pub count: f64,
}

/// `SpawnsRecord`: the processes started since the writer's last record.
#[derive(Debug, Clone, Deserialize)]
pub struct Spawns {
    pub at: f64,
    pub source: String,
    pub lost: Option<f64>,
    pub rows: Vec<SpawnCount>,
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
    pub gpu: Option<f64>,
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
    Check(#[serde(deserialize_with = "classified")] Box<Check>),
    #[serde(rename = "check-reuse")]
    CheckReuse(CheckReuse),
    #[serde(rename = "usage")]
    Usage(Box<UsageRec>),
    #[serde(rename = "context")]
    Context(Context),
    #[serde(rename = "subagent")]
    Subagent(Box<Subagent>),
    #[serde(rename = "review")]
    Review(Box<Review>),
    #[serde(rename = "review-outcome")]
    ReviewOutcome(ReviewOutcome),
    #[serde(rename = "stage")]
    Stage(Stage),
    #[serde(rename = "removed")]
    Removed(Removed),
    #[serde(rename = "tasks")]
    Tasks(Tasks),
    #[serde(rename = "turn")]
    Turn(TurnCategory),
    #[serde(rename = "reclaim")]
    Reclaim(Box<Reclaim>),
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
    EngineError(Box<EngineError>),
    #[serde(rename = "usage-sample")]
    UsageSample(UsageSample),
    #[serde(rename = "machine-sample")]
    MachineSample(MachineSample),
    #[serde(rename = "limit-sample")]
    LimitSample(LimitSample),
    #[serde(rename = "spawns")]
    Spawns(Spawns),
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
            Self::Removed(row) => row.at,
            Self::Tasks(row) => row.at,
            Self::Turn(row) => row.at,
            Self::Reclaim(row) => row.at,
            Self::Denial(row) => row.at,
            Self::Audit(row) | Self::Hook(row) => row.at,
            Self::Job(row) => row.at,
            Self::Request(row) => row.at,
            Self::EngineError(row) => row.at,
            Self::UsageSample(row) => row.at,
            Self::MachineSample(row) => row.at,
            Self::LimitSample(row) => row.at,
            Self::Spawns(row) => row.at,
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

#[cfg(test)]
mod tests {
    use super::Record;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::old_record(r#""full":"cargo nextest run""#, "test")]
    #[case::classified(r#""full":"cargo nextest run","classifier":1"#, "other")]
    #[case::no_command_line(r#""heavy":false"#, "other")]
    fn an_old_check_is_classified_from_its_command_line(#[case] extra: &str, #[case] cls: &str) {
        let line = format!(
            r#"{{"kind":"check","at":1,"repo":"r","command":"c","cls":"other","queuedMs":0,"runMs":0,"exit":0,{extra}}}"#
        );
        let Record::Check(check) = serde_json::from_str(&line).unwrap() else {
            panic!("not a check")
        };

        assert_eq!(check.cls, cls);
    }

    #[test]
    fn a_held_record_stays_small() {
        // the perf parts keep every record of 7 days, so box a variant or a rare field that grows past this
        assert!(size_of::<Record>() <= 256, "{}", size_of::<Record>());
    }
}
