//! The check history record, the workspace's queue class, and the command redaction behind estimate keys
//! (`recordCheck`, `recordKilled` of `src/check-queue.ts`, `src/check-priority.ts`, `src/workspace-class.ts`, `redactCommand` of `src/history.ts`).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_checkq::ticket::Ticket;
use ob_fs::FsError;
use ob_proto::history::{CheckRecord, CommandClass, HistoryRecord, NxStats};
use ob_shellview::js::{self, group, is_match, replace_with, trim, utf16_prefix, words};
use regress::{Match, Regex};
use serde_json::{Map, Number, Value};

/// A history file is cut to its newest half past this many bytes (`MAX_FILE_BYTES`).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// `redactCommand` keeps at most this many characters.
pub const REDACTED_MAX_CHARS: usize = 500;

const SECRET_FLAG: &str = r"--?[\w-]*(?:token|secret|passw|key|auth|cred)[\w-]*";
const VALUE: &str = r#""[^"]*"|'[^']*'|[^\s'"]+"#;

/// One secret shape and what replaces it; `$1` and `$2` in `to` are the match's groups.
struct Redaction {
    re: Regex,
    to: &'static str,
}

static REDACTIONS: LazyLock<Vec<Redaction>> = LazyLock::new(|| {
    let rule = |pattern: &str, flags: &str, to: &'static str| Redaction {
        re: js::re(pattern, flags),
        to,
    };

    vec![
        rule(
            r#"(\b[a-z][a-z0-9+.-]{0,15}://)[^/\s@'"]+@"#,
            "gi",
            "$1***@",
        ),
        rule(
            r#"([?&;][\w-]*(?:token|secret|passw|key|auth|cred|sig)[\w-]*=)[^&\s'"]*"#,
            "gi",
            "$1***",
        ),
        rule(
            r#"(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+"#,
            "gi",
            "$1***",
        ),
        rule(r#"\b(bearer|basic)\s+[^\s'"]+"#, "gi", "$1 ***"),
        rule(
            &format!(r#"(^|[\s'"])([A-Za-z_]\w*)=(?:{VALUE})?"#),
            "g",
            "$1$2=***",
        ),
        rule(
            &format!(r"({SECRET_FLAG})(=|\s+)(?!-)(?:{VALUE})"),
            "gi",
            "$1$2***",
        ),
        rule(
            &format!(r"(-H|--header|--user)(=|\s*)(?:{VALUE})"),
            "g",
            "$1$2***",
        ),
        rule(r#"(\s-u\s*)[^\s'"]*:[^\s'"]*"#, "g", "$1***"),
    ]
});

static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| js::re(r"\s+", "g"));

fn expand(to: &str, msg: &Match, text: &str) -> String {
    let mut out = String::with_capacity(to.len());
    let mut chars = to.chars().peekable();

    while let Some(ch) = chars.next() {
        match (ch, chars.peek().and_then(|data| data.to_digit(10))) {
            ('$', Some(idx)) => {
                chars.next();
                out.push_str(group(msg, text, idx as usize).unwrap_or(""));
            }
            _ => out.push(ch),
        }
    }

    out
}

/// A command line for history: the whole line with what looks like a secret blanked, at most 500 characters.
/// The key of an estimate is built from this text.
pub fn redact_command(command: &str) -> String {
    let flat = replace_with(
        &WHITESPACE,
        &utf16_prefix(trim(command), 2000),
        true,
        |_| " ".to_owned(),
    );
    let blanked = REDACTIONS.iter().fold(flat, |text, res| {
        replace_with(&res.re, &text, true, |msg| expand(res.to, msg, &text))
    });

    utf16_prefix(&blanked, REDACTED_MAX_CHARS)
}

const PROGRAM_PATTERNS: [(&str, &str); 6] = [
    ("git", r"^\s*(git|gh)\b"),
    ("typecheck", r"\b(typecheck|tsc|mypy|pyright|type-check)\b"),
    (
        "lint",
        r"\b(lint|eslint|clippy|ruff|biome|shellcheck|statix)\b",
    ),
    (
        "format",
        r"\b(fmt|format|prettier|rustfmt|nixfmt|treefmt)\b",
    ),
    ("test", r"\b(test|tests|vitest|jest|pytest|spec|e2e)\b"),
    (
        "build",
        r"\b(build|compile|bundle|nix build|cargo build|webpack|vite)\b",
    ),
];
const TASK_RUNNERS: &[&str] = &["just", "make", "task", "nx", "turbo", "mise"];
const PACKAGE_MANAGERS: &[&str] = &["bun", "npm", "pnpm", "yarn"];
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

static CLASS_PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    PROGRAM_PATTERNS
        .iter()
        .map(|(name, pattern)| (*name, js::re(pattern, "")))
        .collect()
});
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| js::re(r"^\w+=", ""));
static LABEL_STOP: LazyLock<Regex> = LazyLock::new(|| js::re(r#"[=:'"$]"#, ""));
static TASK_STOP: LazyLock<Regex> = LazyLock::new(|| js::re(r#"[='"$]"#, ""));

fn is_assignment(word: &str) -> bool {
    is_match(&ASSIGNMENT, word)
}

/// `classifyCommand`: the coarse class of a command.
pub fn classify_command(command: &str) -> CommandClass {
    let name = CLASS_PATTERNS
        .iter()
        .find(|(_, re)| is_match(re, command))
        .map_or("other", |(name, _)| name);

    match name {
        "git" => CommandClass::Git,
        "typecheck" => CommandClass::Typecheck,
        "lint" => CommandClass::Lint,
        "format" => CommandClass::Format,
        "test" => CommandClass::Test,
        "build" => CommandClass::Build,
        _ => CommandClass::Other,
    }
}

/// `commandLabel`: the program and the plain words after it, at most four.
pub fn command_label(command: &str) -> String {
    let all: Vec<&str> = words(command).collect();
    let start = all
        .iter()
        .position(|writer| !is_assignment(writer))
        .unwrap_or(all.len());
    let mut label: Vec<&str> = Vec::new();

    for writer in all.iter().skip(start) {
        if writer.starts_with('-') || is_match(&LABEL_STOP, writer) || label.len() == 4 {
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

/// `commandGroup`: the task a runner runs, else the command's label.
pub fn command_group(command: &str) -> String {
    let all: Vec<&str> = words(command)
        .filter(|writer| !is_assignment(writer))
        .collect();
    let at = all
        .iter()
        .position(|writer| TASK_RUNNERS.contains(writer) || PACKAGE_MANAGERS.contains(writer));

    if let Some(at) = at {
        let rest = runner_args(all.get(at + 1..).unwrap_or_default());
        let runner = all.get(at).copied().unwrap_or("");
        let task = if PACKAGE_MANAGERS.contains(&runner)
            && rest
                .first()
                .is_some_and(|writer| EXEC_WORDS.contains(writer))
        {
            rest.get(1)
        } else {
            rest.first()
        };

        if let Some(task) = task.filter(|tail| !tail.is_empty() && !is_match(&TASK_STOP, tail)) {
            return (*task).to_owned();
        }
    }

    let label = command_label(&all.join(" "));

    if !label.is_empty() {
        return label;
    }

    words(trim(command)).next().unwrap_or("?").to_owned()
}

/// Why a queued check had not started yet; declared in the order `WAIT_CAUSES` lists them, which is the key order of `waitsMs`.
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
    /// The queue's own bookkeeping.
    Overhead,
    /// The check was detached and left waiting.
    Detached,
}

impl WaitCause {
    /// Every cause, in key order.
    pub const ALL: [Self; 8] = [
        Self::Queue,
        Self::HeadOfLine,
        Self::Parallel,
        Self::Heavy,
        Self::Load,
        Self::Cpu,
        Self::Overhead,
        Self::Detached,
    ];

    /// The key it is written under.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::HeadOfLine => "headOfLine",
            Self::Parallel => "parallel",
            Self::Heavy => "heavy",
            Self::Load => "load",
            Self::Cpu => "cpu",
            Self::Overhead => "overhead",
            Self::Detached => "detached",
        }
    }
}

/// Ms waited per cause; a cause with no wait is absent.
pub type WaitsMs = BTreeMap<WaitCause, u64>;

/// `a` plus `b`, cause by cause; a cause that sums to 0 is left out.
pub fn add_waits(lhs: &WaitsMs, right: &WaitsMs) -> WaitsMs {
    WaitCause::ALL
        .iter()
        .filter_map(|ch| {
            let ms = lhs.get(ch).copied().unwrap_or(0) + right.get(ch).copied().unwrap_or(0);

            (ms > 0).then_some((*ch, ms))
        })
        .collect()
}

/// Every ms in `w`.
pub fn total_wait_ms(writer: &WaitsMs) -> u64 {
    writer.values().sum()
}

/// `waits_ms` plus whatever of `queued_ms` it does not account for, put under `cause`.
pub fn with_remainder(waits_ms: &WaitsMs, queued_ms: i64, cause: WaitCause) -> WaitsMs {
    let left = u64::try_from(queued_ms).unwrap_or(0);
    let rest = left.saturating_sub(total_wait_ms(waits_ms));

    add_waits(waits_ms, &WaitsMs::from([(cause, rest)]))
}

/// How a run ended, besides its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "built once per run and matched at once; boxing the variant adds an allocation for nothing"
)]
pub enum Ended {
    /// The command ran to an exit.
    Exited {
        /// Nx cache results, when the run was scanned.
        nx: Option<NxStats>,
        /// The time limit the run had, in seconds.
        limit_seconds: Option<u64>,
    },
    /// Someone stopped it (`recordKilled`).
    Killed,
}

/// The run being recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run<'a> {
    /// The run's ticket.
    pub ticket: &'a Ticket,
    /// Epoch ms when the run started, or when the queue gave up.
    pub started_ms: i64,
    /// Epoch ms when it ended; none for a check that never ran.
    pub ended_ms: Option<i64>,
    /// The exit code.
    pub exit: i64,
    /// What held the run back while it queued.
    pub waits_ms: &'a WaitsMs,
    /// How it ended.
    pub ended: Ended,
}

/// The `check` record of `run` (`appendCheck`).
pub fn check_record(run: &Run<'_>) -> CheckRecord {
    let me = run.ticket;
    let at = run.ended_ms.unwrap_or(run.started_ms);
    let queued_ms = run.started_ms - me.queued_at_ms;
    let waits = with_remainder(
        run.waits_ms,
        queued_ms,
        if me.hold.is_some() {
            WaitCause::Detached
        } else {
            WaitCause::Overhead
        },
    );
    let (nx, limit_s, killed) = match &run.ended {
        Ended::Exited { nx, limit_seconds } => (nx.clone(), limit_seconds.map(Number::from), None),
        Ended::Killed => (None, None, Some(true)),
    };

    CheckRecord {
        at: u64::try_from(at).unwrap_or(0),
        repo: me.repo.clone(),
        command: command_label(&me.command),
        full: Some(redact_command(&me.command)),
        group: Some(command_group(&me.command)),
        cls: classify_command(&me.command),
        queued_ms: Number::from(queued_ms),
        waits_ms: (!waits.is_empty()).then(|| {
            waits
                .iter()
                .map(|(ch, ms)| (ch.as_str().to_owned(), Number::from(*ms)))
                .collect()
        }),
        heavy: me.is_heavy().then_some(true),
        run_ms: Number::from(run.ended_ms.map_or(0, |end| end - run.started_ms)),
        exit: run.exit,
        killed,
        limit_s,
        nx,
        extra: Map::new(),
    }
}

const RECORD_ORDER: [&str; 15] = [
    "kind", "at", "repo", "command", "full", "group", "cls", "queuedMs", "runMs", "exit", "nx",
    "limitS", "killed", "waitsMs", "heavy",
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

/// The JSON line of `record` with its keys in the order the TypeScript writer builds them, so both write the same bytes.
pub fn record_line(record: &CheckRecord) -> Option<Value> {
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
pub fn history_file(history_dir: &Path, ws: &str) -> PathBuf {
    history_dir.join(format!("{}.jsonl", safe_name(ws)))
}

fn io_error(path: &Path, source: io::Error) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn cut_to_newest_half(path: &Path) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    let lines: Vec<&str> = text
        .split('\n')
        .filter(|lhs_line| !lhs_line.is_empty())
        .collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

    fs::write(path, format!("{kept}\n"))
}

/// Append one line to `ws`'s history file under `history_dir` (folder mode 0700, file 0600) and cut the file to its newest half past `max_bytes`.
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
        cut_to_newest_half(&path).map_err(|source| io_error(&path, source))?;
    }

    Ok(())
}

/// Append the run to its workspace's history. Best effort, as `recordCheck` is: a failure is returned for the caller to drop, and the check's exit code never depends on it.
pub fn record_run(history_dir: &Path, run: &Run<'_>) -> Result<(), FsError> {
    let record = check_record(run);
    let line = record_line(&record).unwrap_or(Value::Null);

    append_line(history_dir, &run.ticket.ws, &line, MAX_FILE_BYTES)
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
pub fn queue_class(config: &Value, facts: &ClaimFacts) -> Class {
    class_info(config, &priority_of(config, facts))
}

/// The class that starts first among `classes`; the earlier one on a tie.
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
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const HIGH: &str = "\u{f0737}";
    const NORMAL: &str = "\u{f070b}";
    const LOW: &str = "\u{f072e}";

    fn long() -> String {
        format!("echo héllo wörld {}", "x".repeat(600))
    }

    fn cut_long() -> String {
        format!("echo héllo wörld {}", "x".repeat(483))
    }

    #[rstest]
    #[case("nx run web:test --skip-nx-cache", "nx run web:test --skip-nx-cache")]
    #[case("  API_TOKEN=abc123  just   check ", "API_TOKEN=*** just check")]
    #[case(
        "curl -H 'Authorization: Bearer abcdef' https://me:pw@host/x?token=zzz&a=1",
        "curl -H *** https://***@host/x?token=***&a=1"
    )]
    #[case(
        "tool --api-key sk123 --name=x -u bob:secret",
        "tool --api-key *** --name=x -u ***"
    )]
    #[case(
        "bash -c \"FOO=bar cargo clippy -p ob-check\"",
        "bash -c \"FOO=*** cargo clippy -p ob-check\""
    )]
    #[case(
        "cd /x && just --justfile ci.just build",
        "cd /x && just --justfile ci.just build"
    )]
    fn redacts(#[case] command: &str, #[case] want: &str) {
        assert_eq!(redact_command(command), want);
    }

    #[test]
    fn redaction_is_cut_at_500_code_units() {
        assert_eq!(redact_command(&long()), cut_long());
    }

    #[rstest]
    #[case("nx run web:test --skip-nx-cache", "nx run", "run", CommandClass::Test)]
    #[case(
        "  API_TOKEN=abc123  just   check ",
        "just check",
        "check",
        CommandClass::Other
    )]
    #[case("curl -H x", "curl", "curl", CommandClass::Other)]
    #[case(
        "bash -c \"FOO=bar cargo clippy -p ob-check\"",
        "bash",
        "bash",
        CommandClass::Lint
    )]
    #[case(
        "cargo test -p ob-check record",
        "cargo test",
        "cargo test",
        CommandClass::Test
    )]
    #[case("bun run lint", "bun run lint", "lint", CommandClass::Lint)]
    #[case(
        "vitest run src/a.ts",
        "vitest run src/a.ts",
        "vitest run src/a.ts",
        CommandClass::Test
    )]
    #[case(
        "cd /x && just --justfile ci.just build",
        "cd /x && just",
        "build",
        CommandClass::Build
    )]
    fn describes_commands(
        #[case] command: &str,
        #[case] label: &str,
        #[case] group: &str,
        #[case] cls: CommandClass,
    ) {
        assert_eq!(command_label(command), label);
        assert_eq!(command_group(command), group);
        assert_eq!(classify_command(command), cls);
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a test builder: each flag is one independent fact"
    )]
    fn ticket(command: &str, heavy: bool, hold: bool) -> Ticket {
        Ticket {
            pid: 1,
            ws: "w s".to_owned(),
            repo: "overbridge".to_owned(),
            command: command.to_owned(),
            queued_at_ms: 1000,
            priority: None,
            rank: None,
            icon: None,
            heavy: heavy.then_some(true),
            run_pid: None,
            running_since_ms: None,
            hold: hold.then(|| ob_checkq::ticket::TicketHold {
                stamp: "s".to_owned(),
                pass_dir: "p".to_owned(),
            }),
        }
    }

    const CMD: &str = "cargo test -p ob-check record";

    #[test]
    fn appends_the_bytes_the_typescript_writer_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let history = dir.path().join("history");
        let ran = ticket(CMD, true, false);
        let held = ticket(CMD, false, true);
        let plain = ticket(CMD, false, false);
        let waits = WaitsMs::from([(WaitCause::Load, 1500), (WaitCause::Queue, 500)]);
        let cpu = WaitsMs::from([(WaitCause::Cpu, 7)]);
        let none = WaitsMs::new();
        let runs = [
            Run {
                ticket: &ran,
                started_ms: 5000,
                ended_ms: Some(9000),
                exit: 0,
                waits_ms: &waits,
                ended: Ended::Exited {
                    nx: None,
                    limit_seconds: Some(120),
                },
            },
            Run {
                ticket: &held,
                started_ms: 5000,
                ended_ms: None,
                exit: 143,
                waits_ms: &cpu,
                ended: Ended::Killed,
            },
            Run {
                ticket: &plain,
                started_ms: 2000,
                ended_ms: Some(2500),
                exit: 1,
                waits_ms: &none,
                ended: Ended::Exited {
                    nx: None,
                    limit_seconds: None,
                },
            },
        ];

        for run in &runs {
            record_run(&history, run).unwrap();
        }

        let want = concat!(
            r#"{"kind":"check","at":9000,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":4000,"runMs":4000,"exit":0,"limitS":120,"waitsMs":{"queue":500,"load":1500,"overhead":2000},"heavy":true}"#,
            "\n",
            r#"{"kind":"check","at":5000,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":4000,"runMs":0,"exit":143,"killed":true,"waitsMs":{"cpu":7,"detached":3993}}"#,
            "\n",
            r#"{"kind":"check","at":2500,"repo":"overbridge","command":"cargo test","full":"cargo test -p ob-check record","group":"cargo test","cls":"test","queuedMs":1000,"runMs":500,"exit":1,"waitsMs":{"overhead":1000}}"#,
            "\n",
        );

        assert_eq!(fs::read_to_string(history.join("w_s.jsonl")).unwrap(), want);
    }

    #[test]
    fn a_full_file_is_cut_to_its_newest_half() {
        let dir = tempfile::tempdir().unwrap();

        for count in 0..5 {
            append_line(dir.path(), "ws", &json!({ "n": count }), 24).unwrap();
        }

        assert_eq!(
            fs::read_to_string(dir.path().join("ws.jsonl")).unwrap(),
            "{\"n\":2}\n{\"n\":3}\n{\"n\":4}\n"
        );
    }

    #[rstest]
    #[case(&[(WaitCause::Load, 5)], 3, WaitCause::Overhead, &[(WaitCause::Load, 5)])]
    #[case(&[(WaitCause::Load, 5)], 12, WaitCause::Detached, &[(WaitCause::Load, 5), (WaitCause::Detached, 7)])]
    #[case(&[], 0, WaitCause::Overhead, &[])]
    #[case(&[], -4, WaitCause::Overhead, &[])]
    fn waits_get_the_remainder(
        #[case] have: &[(WaitCause, u64)],
        #[case] queued: i64,
        #[case] cause: WaitCause,
        #[case] want: &[(WaitCause, u64)],
    ) {
        let have: WaitsMs = have.iter().copied().collect();
        let want: WaitsMs = want.iter().copied().collect();

        assert_eq!(with_remainder(&have, queued, cause), want);
    }

    fn config(rules: &Value, priority: Option<&str>) -> Value {
        let mut queue = json!({
            "classes": [
                { "name": "high", "icon": HIGH },
                { "name": "normal", "icon": NORMAL, "default": true },
                { "name": "low", "icon": LOW, "background": true },
            ],
            "priorityRules": rules,
        });

        if let Some(pred) = priority {
            queue["priority"] = json!(pred);
        }

        json!({ "checkQueue": queue })
    }

    fn rules() -> Value {
        json!([
            { "priority": "high", "branch": "^fix/" },
            { "priority": "low", "item": "^9" },
            { "priority": "low", "label": "slow" },
        ])
    }

    fn class(name: &str, rank: u32, icon: &str) -> Class {
        Class {
            name: name.to_owned(),
            rank,
            icon: icon.to_owned(),
        }
    }

    #[rstest]
    #[case(json!([]), Some("low"), ClaimFacts::default(), class("low", 2, LOW))]
    #[case(json!([]), None, ClaimFacts::default(), class("normal", 1, NORMAL))]
    #[case(rules(), None, ClaimFacts { branch: Some("fix/1-a".into()), ..ClaimFacts::default() }, class("high", 0, HIGH))]
    #[case(rules(), None, ClaimFacts { branch: Some("feat/9".into()), item: Some("9".into()), ..ClaimFacts::default() }, class("low", 2, LOW))]
    #[case(rules(), None, ClaimFacts { labels: vec!["a".into(), "slow".into()], ..ClaimFacts::default() }, class("low", 2, LOW))]
    #[case(rules(), None, ClaimFacts::default(), class("normal", 1, NORMAL))]
    #[case(json!([]), Some("nope"), ClaimFacts::default(), class("normal", 1, NORMAL))]
    fn queue_classes(
        #[case] rules: Value,
        #[case] priority: Option<&str>,
        #[case] facts: ClaimFacts,
        #[case] want: Class,
    ) {
        assert_eq!(queue_class(&config(&rules, priority), &facts), want);
    }

    #[test]
    fn a_workspace_takes_its_highest_claim() {
        let low = config(&json!([]), Some("low"));
        let high = config(&json!([]), Some("high"));
        let claim = |config| ClaimContext {
            config,
            branch: None,
            item: None,
            repo: None,
        };

        assert_eq!(workspace_class(&[], &|_, _| None), None);
        assert_eq!(
            workspace_class(&[claim(&low), claim(&high), claim(&low)], &|_, _| None),
            Some(class("high", 0, HIGH))
        );
    }

    #[test]
    fn type_and_label_rules_look_the_item_up() {
        let cfg = config(&json!([{ "priority": "high", "type": "^Story$" }]), None);
        let claim = ClaimContext {
            config: &cfg,
            branch: Some("feat/7-x".to_owned()),
            item: Some("7".to_owned()),
            repo: Some("app".to_owned()),
        };
        let story = |repo: &str, item: &str| {
            (repo == "app" && item == "7").then(|| ItemFacts {
                kind: Some("Story".to_owned()),
                labels: vec![],
            })
        };

        assert_eq!(claim_class(&claim, &story), class("high", 0, HIGH));
        assert_eq!(
            claim_class(&claim, &|_, _| None),
            class("normal", 1, NORMAL)
        );
    }
}
