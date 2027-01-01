//! The check history record, the workspace's queue class, and the command redaction behind estimate keys.

use ob_shellview::Vocabulary;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use ob_checkq::cgroup::Usage;
use ob_checkq::ticket::Ticket;
use ob_fs::FsError;
use ob_proto::history::{
    CLASSIFIER, CheckCounts, CheckRecord, CheckReuseRecord, CheckRunMode, CommandClass,
    HistoryRecord, NxStats, ReuseOutcome,
};
use ob_shellview::js::{is_match, trim, words};
use ob_shellview::{CheckKind, check_kind, redact_command};
use regress::Regex;
use serde_json::{Map, Number, Value};

use crate::reason::Failure;

use crate::changed::Planner;
use crate::targets::targets_of;

/// A history file is cut to its newest half past this many bytes.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Task runners no provider owns.
const TASK_RUNNERS: &[&str] = &["just", "make", "task", "mise"];
const VALUE_FLAGS: &[&str] = &[
    "-C",
    "-f",
    "-d",
    "-w",
    "--justfile",
    "--working-directory",
    "--directory",
    "-j",
    "-E",
    "-l",
    "--file",
    "--filter",
    "--cwd",
    "--prefix",
    "--workspace",
    "--set",
];
const EXEC_WORDS: &[&str] = &["run", "x", "exec", "dlx"];

const LABEL_STOP: [char; 5] = ['=', ':', '\'', '"', '$'];
const TASK_STOP: [char; 4] = ['=', '\'', '"', '$'];

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

/// The class of a command: what it checks, by `recipes` (the repo's `check-kinds`) before the built-in tables.
#[must_use]
pub fn classify_command(
    command: &str,
    recipes: &[(String, CheckKind)],
    vocabulary: Vocabulary,
) -> CommandClass {
    match check_kind(command, recipes, vocabulary) {
        CheckKind::Test => CommandClass::Test,
        CheckKind::Lint => CommandClass::Lint,
        CheckKind::Typecheck => CommandClass::Typecheck,
        CheckKind::Format => CommandClass::Format,
        CheckKind::Build => CommandClass::Build,
        CheckKind::Budget => CommandClass::Budget,
        CheckKind::Deps => CommandClass::Deps,
        CheckKind::Visual => CommandClass::Visual,
        CheckKind::Docs => CommandClass::Docs,
        CheckKind::Codegen => CommandClass::Codegen,
        CheckKind::Git => CommandClass::Git,
        CheckKind::Other => CommandClass::Other,
    }
}

/// The program and the plain words after it, at most four.
#[must_use]
pub fn command_label(command: &str) -> String {
    let all: Vec<&str> = words(command).collect();
    let start = all
        .iter()
        .position(|writer| !is_assignment(writer))
        .unwrap_or(all.len());
    let mut label: Vec<&str> = Vec::new();

    for writer in all.iter().skip(start) {
        if writer.starts_with('-') || writer.contains(LABEL_STOP) || label.len() == 4 {
            break;
        }
        label.push(writer);
    }

    label.join(" ")
}

fn runner_args<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut iter = words.iter();

    while let Some(writer) = iter.next() {
        if VALUE_FLAGS.contains(writer) {
            iter.next();
        } else if !writer.starts_with('-') {
            out.push(*writer);
        }
    }

    out
}

/// The task a runner runs, else the command's label.
#[must_use]
pub fn command_group(command: &str, vocabulary: Vocabulary) -> String {
    let all: Vec<&str> = words(command)
        .filter(|writer| !is_assignment(writer))
        .collect();
    let at = all.iter().position(|writer| {
        TASK_RUNNERS.contains(writer)
            || vocabulary.runs_named_tasks(writer)
            || vocabulary.is_package_manager(writer)
    });

    if let Some(at) = at {
        let rest = runner_args(all.get(at.saturating_add(1)..).unwrap_or_default());
        let runner = all.get(at).copied().unwrap_or("");
        let task = if vocabulary.is_package_manager(runner)
            && rest
                .first()
                .is_some_and(|writer| EXEC_WORDS.contains(writer))
        {
            rest.get(1)
        } else {
            rest.first()
        };

        if let Some(task) = task.filter(|tail| !tail.is_empty() && !tail.contains(TASK_STOP)) {
            return (*task).to_owned();
        }
    }

    let label = command_label(&all.join(" "));

    if !label.is_empty() {
        return label;
    }

    words(trim(command)).next().unwrap_or("?").to_owned()
}

/// Why a queued check had not started yet; declaration order is the key order of `waitsMs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WaitCause {
    /// A ticket ahead had not started.
    Queue,
    /// A ticket ahead had not started, and one of those was a heavy ticket held by `heavy-max-parallel`.
    HeadOfLine,
    /// `max-parallel` runs were going.
    Parallel,
    /// This ticket is heavy and `heavy-max-parallel` heavy runs were going.
    Heavy,
    /// The machine load was over the limit.
    Load,
    /// The CPU was over the limit.
    Cpu,
    Memory,
    /// The queue's own bookkeeping.
    Overhead,
    /// The check was detached and left waiting.
    Detached,
}

impl WaitCause {
    /// Every cause, in key order.
    pub const ALL: [Self; 9] = [
        Self::Queue,
        Self::HeadOfLine,
        Self::Parallel,
        Self::Heavy,
        Self::Load,
        Self::Cpu,
        Self::Memory,
        Self::Overhead,
        Self::Detached,
    ];

    /// The key it is written under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::HeadOfLine => "headOfLine",
            Self::Parallel => "parallel",
            Self::Heavy => "heavy",
            Self::Load => "load",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Overhead => "overhead",
            Self::Detached => "detached",
        }
    }
}

/// Ms waited per cause; a cause with no wait is absent.
pub type WaitsMs = BTreeMap<WaitCause, u64>;

/// `a` plus `b`, cause by cause; a cause that sums to 0 is left out.
#[must_use]
pub fn add_waits(lhs: &WaitsMs, right: &WaitsMs) -> WaitsMs {
    WaitCause::ALL
        .iter()
        .filter_map(|ch| {
            let ms = lhs
                .get(ch)
                .copied()
                .unwrap_or(0)
                .saturating_add(right.get(ch).copied().unwrap_or(0));

            (ms > 0).then_some((*ch, ms))
        })
        .collect()
}

#[must_use]
pub fn total_wait_ms(writer: &WaitsMs) -> u64 {
    writer.values().sum()
}

/// `waits_ms` plus whatever of `queued_ms` it does not account for, put under `cause`.
#[must_use]
pub fn with_remainder(waits_ms: &WaitsMs, queued_ms: i64, cause: WaitCause) -> WaitsMs {
    let left = u64::try_from(queued_ms).unwrap_or(0);
    let rest = left.saturating_sub(total_wait_ms(waits_ms));

    add_waits(waits_ms, &WaitsMs::from([(cause, rest)]))
}

/// How a run ended, besides its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The command ran to an exit.
    Exited {
        /// Nx cache results, when the run was scanned.
        nx: Option<Box<NxStats>>,
        /// The time limit the run had, in seconds.
        limit_seconds: Option<u64>,
        /// Why it failed; none for a pass, a timeout or a queue give-up.
        failure: Option<Failure>,
        /// What the tool counted, when its output was kept.
        counts: Option<Box<CheckCounts>>,
    },
    /// Someone stopped it.
    Killed,
}

/// The run being recorded.
#[derive(Debug, Clone)]
pub struct Run<'a> {
    /// The run's ticket.
    pub ticket: &'a Ticket,
    /// The repo's `check-kinds`.
    pub recipes: &'a [(String, CheckKind)],
    /// The tool names that classify the command.
    pub vocabulary: Vocabulary,
    /// The build tools that read the command's targets.
    pub planners: &'a [Planner],
    /// Epoch ms when the run started, or when the queue gave up.
    pub started_ms: i64,
    /// Epoch ms when it ended; none for a check that never ran.
    pub ended_ms: Option<i64>,
    /// The exit code.
    pub exit: i64,
    /// What held the run back while it queued.
    pub waits_ms: &'a WaitsMs,
    /// The queue-order part of `waits_ms`, by what held the head ticket.
    pub head_ms: &'a WaitsMs,
    /// How it ended.
    pub ended: Ended,
    pub usage: Option<Usage>,
    /// The worktree's tree when the command started; none when it never ran or git could not say.
    pub tree: Option<&'a str>,
    /// The 1-minute load when the command started, in percent of the cores; none when it never ran.
    pub load_percent: Option<u64>,
    /// The folder of the worktree the command runs in, empty at the root.
    pub dir: &'a str,
    pub mode: CheckRunMode,
}

/// `waits` under its record keys; none when nothing waited.
fn keyed(waits: &WaitsMs) -> Option<BTreeMap<String, Number>> {
    (!waits.is_empty()).then(|| {
        waits
            .iter()
            .map(|(ch, ms)| (ch.as_str().to_owned(), Number::from(*ms)))
            .collect()
    })
}

/// The `check` record of `run`.
pub fn build(run: &Run<'_>) -> CheckRecord {
    let me = run.ticket;
    let at = run.ended_ms.unwrap_or(run.started_ms);
    let queued_ms = run.started_ms.saturating_sub(me.queued_at_ms);
    let waits = with_remainder(
        run.waits_ms,
        queued_ms,
        if me.hold.is_some() {
            WaitCause::Detached
        } else {
            WaitCause::Overhead
        },
    );
    let (nx, limit_s, counts, killed, failure) = match &run.ended {
        Ended::Exited {
            nx,
            limit_seconds,
            failure,
            counts,
        } => (
            nx.as_deref().cloned(),
            limit_seconds.map(Number::from),
            counts.as_deref().cloned(),
            None,
            failure.clone(),
        ),
        Ended::Killed => (None, None, None, Some(true), None),
    };
    let found = targets_of(&me.command, run.vocabulary, run.planners);

    CheckRecord {
        at: u64::try_from(at).unwrap_or(0),
        repo: me.repo.clone(),
        command: command_label(&me.command),
        full: Some(redact_command(&me.command)),
        group: Some(command_group(&me.command, run.vocabulary)),
        cls: classify_command(&me.command, run.recipes, run.vocabulary),
        classifier: Some(CLASSIFIER),
        queued_ms: Number::from(queued_ms),
        waits_ms: keyed(&waits),
        head_ms: keyed(run.head_ms),
        heavy: me.is_heavy().then_some(true),
        run_ms: Number::from(
            run.ended_ms
                .map_or(0, |end| end.saturating_sub(run.started_ms)),
        ),
        exit: run.exit,
        killed,
        limit_s,
        nx,
        peak_bytes: run.usage.map(|used| Number::from(used.peak_bytes)),
        cpu_ms: run.usage.map(|used| Number::from(used.cpu_ms)),
        gpu_ms: run.usage.and_then(|used| used.gpu_ms).map(Number::from),
        failed_tests: failure
            .as_ref()
            .and_then(|found| found.failed_tests)
            .map(Number::from),
        reason: failure.map(|found| found.reason),
        tree: run.tree.map(str::to_owned),
        dir: (!run.dir.is_empty()).then(|| run.dir.to_owned()),
        targets: found
            .as_ref()
            .filter(|found| !found.targets.is_empty())
            .map(|found| found.targets.clone()),
        tool: found.map(|found| found.tool),
        counts,
        mode: Some(run.mode.clone()),
        detached: me.hold.is_some().then_some(true),
        load_percent: run.load_percent.map(Number::from),
        extra: Map::new(),
    }
}

const RECORD_ORDER: [&str; 29] = [
    "kind",
    "at",
    "repo",
    "command",
    "full",
    "group",
    "cls",
    "queuedMs",
    "runMs",
    "exit",
    "nx",
    "limitS",
    "killed",
    "waitsMs",
    "headMs",
    "heavy",
    "peakBytes",
    "cpuMs",
    "gpuMs",
    "reason",
    "failedTests",
    "tree",
    "dir",
    "tool",
    "targets",
    "counts",
    "mode",
    "detached",
    "loadPercent",
];

fn in_order(mut fields: Map<String, Value>, order: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();

    for key in order {
        if let Some(value) = fields.shift_remove(*key) {
            out.insert((*key).to_owned(), value);
        }
    }
    out.extend(fields);
    out
}

/// The JSON line of `record`; its key order is fixed, so every writer produces the same bytes.
#[must_use]
pub fn line(record: &CheckRecord) -> Option<Value> {
    let Value::Object(fields) =
        serde_json::to_value(HistoryRecord::Check(Box::new(record.clone()))).ok()?
    else {
        return None;
    };
    let mut line = in_order(fields, &RECORD_ORDER);

    if let Some(Value::Object(waits)) = line.get_mut("waitsMs") {
        let causes: Vec<&str> = WaitCause::ALL.iter().map(|ch| ch.as_str()).collect();

        *waits = in_order(std::mem::take(waits), &causes);
    }

    Some(Value::Object(line))
}

/// `ws` as a file name: anything outside `[A-Za-z0-9_@.-]` becomes `_`.
#[must_use]
pub fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// `<history_dir>/<ws>.jsonl`.
#[must_use]
pub fn history_file(history_dir: &Path, ws: &str) -> PathBuf {
    history_dir.join(format!("{}.jsonl", safe_name(ws)))
}

fn io_error(path: &Path, source: io::Error) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Append one line to `ws`'s history file under `history_dir` (folder mode 0700, file 0600) and cut the file to its newest half past `max_bytes`.
///
/// # Errors
///
/// Returns an [`FsError`] when the folder or file cannot be created, written or cut.
pub fn append_line(
    history_dir: &Path,
    ws: &str,
    line: &Value,
    max_bytes: u64,
) -> Result<(), FsError> {
    let path = history_file(history_dir, ws);

    if !history_dir.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(history_dir)
            .map_err(|source| io_error(history_dir, source))?;
    }
    ob_fs::append(&path, std::slice::from_ref(line))?;

    if fs::metadata(&path).is_ok_and(|msg| msg.len() > max_bytes) {
        ob_fs::cut_to_newest_half(&path).map_err(|source| io_error(&path, source))?;
    }

    Ok(())
}

/// Append the run to its workspace's history. Best effort: a failure is returned for the caller to drop, and the check's exit code never depends on it.
///
/// # Errors
///
/// Returns an [`FsError`] when the history file cannot be written.
pub fn append(history_dir: &Path, run: &Run<'_>) -> Result<(), FsError> {
    let record = build(run);
    let line = line(&record).unwrap_or(Value::Null);

    append_line(history_dir, &run.ticket.ws, &line, MAX_FILE_BYTES)
}

/// The `check-reuse` record of a call answered at `at` without running `command`.
#[must_use]
pub fn reuse(
    at: i64,
    repo: &str,
    command: &str,
    (recipes, vocabulary): (&[(String, CheckKind)], Vocabulary),
    outcome: ReuseOutcome,
) -> CheckReuseRecord {
    CheckReuseRecord {
        at: u64::try_from(at).unwrap_or(0),
        repo: repo.to_owned(),
        command: command_label(command),
        full: Some(redact_command(command)),
        group: Some(command_group(command, vocabulary)),
        cls: classify_command(command, recipes, vocabulary),
        classifier: Some(CLASSIFIER),
        outcome,
        extra: Map::new(),
    }
}

/// Append a reuse to `ws`'s history, best effort like [`append`].
///
/// # Errors
///
/// Returns an [`FsError`] when the history file cannot be written.
pub fn append_reuse(history_dir: &Path, ws: &str, record: CheckReuseRecord) -> Result<(), FsError> {
    let line =
        serde_json::to_value(HistoryRecord::CheckReuse(Box::new(record))).unwrap_or(Value::Null);

    append_line(history_dir, ws, &line, MAX_FILE_BYTES)
}

/// A queue class as tickets and the sidebar carry it: `rank` 0 starts first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    /// The class name.
    pub name: String,
    /// Its place in the root `priority-classes`, highest first.
    pub rank: u32,
    /// One column wide.
    pub icon: String,
}

/// What the priority rules can see of a claim or a work item; an unknown fact never matches a pattern.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaimFacts {
    /// The claim's branch.
    pub branch: Option<String>,
    /// The work item id.
    pub item: Option<String>,
    /// The item's type, such as Jira's `Story`.
    pub kind: Option<String>,
    /// The item's labels.
    pub labels: Vec<String>,
}

/// One claimed repo of a workspace, as the class rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimContext<'a> {
    /// The repo's resolved config JSON.
    pub config: &'a Value,
    /// The claim's branch.
    pub branch: Option<String>,
    /// The work item id the branch names (the provider's `idFromBranch`), looked up by the caller.
    pub item: Option<String>,
    /// The registered repo name, so `type` and `label` rules can look up the item.
    pub repo: Option<String>,
}

fn classes_of(config: &Value) -> &[Value] {
    config
        .pointer("/checkQueue/classes")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn class_name(class: &Value) -> Option<&str> {
    class.get("name").and_then(Value::as_str)
}

/// The class a claim gets when no rule or repo setting names one: the one marked `default`, else the first.
pub fn default_class_name(config: &Value) -> String {
    let classes = classes_of(config);

    classes
        .iter()
        .find(|ch| ch.get("default").and_then(Value::as_bool) == Some(true))
        .or_else(|| classes.first())
        .and_then(class_name)
        .unwrap_or("")
        .to_owned()
}

/// `name`'s place in the classes; an unknown name gets the default class's.
pub fn class_info(config: &Value, name: &str) -> Class {
    let classes = classes_of(config);
    let at = classes
        .iter()
        .position(|ch| class_name(ch) == Some(name))
        .unwrap_or_else(|| {
            let default = default_class_name(config);

            classes
                .iter()
                .position(|ch| class_name(ch) == Some(default.as_str()))
                .unwrap_or(0)
        });
    let class = classes.get(at);

    Class {
        name: class.and_then(class_name).unwrap_or(name).to_owned(),
        rank: u32::try_from(at).unwrap_or(u32::MAX),
        icon: class
            .and_then(|ch| ch.get("icon"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    }
}

fn matches_any<'a>(pattern: Option<&str>, values: impl IntoIterator<Item = &'a str>) -> bool {
    let Some(pattern) = pattern else {
        return true;
    };
    let Ok(re) = Regex::new(pattern) else {
        return false;
    };

    values.into_iter().any(|value| is_match(&re, value))
}

fn rule_matches(rule: &Value, facts: &ClaimFacts) -> bool {
    let pattern = |key: &str| rule.get(key).and_then(Value::as_str);

    matches_any(pattern("branch"), facts.branch.as_deref())
        && matches_any(pattern("item"), facts.item.as_deref())
        && matches_any(pattern("type"), facts.kind.as_deref())
        && matches_any(pattern("label"), facts.labels.iter().map(String::as_str))
}

fn priority_rules(config: &Value) -> &[Value] {
    config
        .pointer("/checkQueue/priorityRules")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The class name of a claim or work item: the first matching rule's, else the repo's `priority`, else the default class.
pub fn priority_of(config: &Value, facts: &ClaimFacts) -> String {
    priority_rules(config)
        .iter()
        .find(|res| rule_matches(res, facts))
        .and_then(|res| res.get("priority").and_then(Value::as_str))
        .map(str::to_owned)
        .or_else(|| {
            config
                .pointer("/checkQueue/priority")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| default_class_name(config))
}

/// The class `config`'s `checkQueue` gives these facts.
#[must_use]
pub fn queue_class(config: &Value, facts: &ClaimFacts) -> Class {
    class_info(config, &priority_of(config, facts))
}

/// The class that starts first among `classes`; the earlier one on a tie.
#[must_use]
pub fn highest(classes: &[Class]) -> Option<&Class> {
    classes.iter().min_by_key(|ch| ch.rank)
}

/// The type and labels of a work item, as the work list cache holds them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFacts {
    /// The item's type.
    pub kind: Option<String>,
    /// The item's labels.
    pub labels: Vec<String>,
}

fn needs_item_facts(config: &Value) -> bool {
    priority_rules(config).iter().any(|res| {
        res.get("type").is_some_and(|value| !value.is_null())
            || res.get("label").is_some_and(|value| !value.is_null())
    })
}

/// The class of one claim.
pub fn claim_class(
    claim: &ClaimContext<'_>,
    facts_of: &dyn Fn(&str, &str) -> Option<ItemFacts>,
) -> Class {
    let known = match (&claim.item, &claim.repo) {
        (Some(item), Some(repo)) if needs_item_facts(claim.config) => facts_of(repo, item),
        _ => None,
    }
    .unwrap_or_default();

    queue_class(
        claim.config,
        &ClaimFacts {
            branch: claim.branch.clone(),
            item: claim.item.clone(),
            kind: known.kind,
            labels: known.labels,
        },
    )
}

/// A workspace's class: the highest of its claims', so its card and every check it queues agree. None for no claims.
pub fn workspace_class(
    claims: &[ClaimContext<'_>],
    facts_of: &dyn Fn(&str, &str) -> Option<ItemFacts>,
) -> Option<Class> {
    let classes: Vec<Class> = claims.iter().map(|ch| claim_class(ch, facts_of)).collect();

    highest(&classes).cloned()
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
