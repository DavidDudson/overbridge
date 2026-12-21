//! Call rows: one `call` history line per overbridge call.
//!
//! Usage and latency of every command can be queried later (`history --by calls`, the Stats tab). A row holds the command words that name the command and the names of the flags,
//! never a value, a positional or any text of the call.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

pub use ob_proto::history::CallRoute;
use ob_proto::history::{CallCaller, CallOutcome, CallRecord, CallSurface, HistoryRecord};
use ob_proto::tools::Table;
use serde_json::Number;

/// Call rows are small and old ones matter little: past this the older half is dropped.
const CALLS_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The first words of calls that are not worth a row: the hooks run on every tool call and have their own records, and the
/// panes and the server run for a whole session, so their time says nothing about latency.
const UNRECORDED: [&str; 12] = [
    "guard",
    "permission-gate",
    "agent-gate",
    "git-hook",
    "hook",
    "serve",
    "sidebar",
    "perf",
    "turns",
    "diff-viewer",
    "diff-pane",
    "local-review-pane",
];

/// The longest word or flag name a row keeps.
const WORD_MAX: usize = 32;

/// The file every call of the root appends to.
#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("calls").join("calls.jsonl")
}

/// What a call's words say about it, without any value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Shape {
    cmd: Vec<String>,
    flags: Vec<String>,
    argc: u64,
}

fn is_word(text: &str) -> bool {
    text.len() <= WORD_MAX
        && text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

/// The flag name of `word` (`--json`, from `--json=1`) when it is a long flag with a plain name.
fn flag_name(word: &str) -> Option<&str> {
    let name = word.split('=').next()?;
    let bare = name.strip_prefix("--")?;

    is_word(bare).then_some(name)
}

/// The shape of a call with arguments `words` (the program name left out).
///
/// The command is the longest run of leading plain words that is one of `table`'s CLI paths, else the first word when it
/// reads as a command name. Words after `--` belong to the command being run and count as one.
#[must_use]
fn shape(words: &[String], table: &Table) -> Shape {
    let mut parts = words.split(|word| word == "--");
    let head = parts.next().unwrap_or_default();
    let rest = u64::from(parts.next().is_some());

    let plain: Vec<&str> = head
        .iter()
        .map(String::as_str)
        .filter(|word| !word.starts_with('-'))
        .collect();

    let mut cmd: Vec<String> = table
        .tools
        .iter()
        .filter(|tool| {
            tool.cli.len() <= plain.len()
                && tool
                    .cli
                    .iter()
                    .zip(&plain)
                    .all(|(left, right)| left == right)
        })
        .map(|tool| tool.cli.clone())
        .max_by_key(Vec::len)
        .unwrap_or_default();
    if cmd.is_empty() {
        // only a first word that is no flag's value: `--ws name status` names no command
        cmd = head
            .first()
            .filter(|word| is_word(word))
            .map_or_else(Vec::new, |word| vec![word.clone()]);
    }

    let mut flags: Vec<String> = Vec::new();
    for name in head.iter().filter_map(|word| flag_name(word)) {
        if !flags.iter().any(|seen| seen == name) {
            flags.push(name.to_owned());
        }
    }

    Shape {
        cmd,
        flags,
        argc: u64::try_from(plain.len())
            .unwrap_or(u64::MAX)
            .saturating_add(rest),
    }
}

/// The shape of a call against the committed tools table; none when the table cannot be read.
#[must_use]
fn shape_of(words: &[String]) -> Option<Shape> {
    static TABLE: std::sync::OnceLock<Option<Table>> = std::sync::OnceLock::new();

    TABLE
        .get_or_init(|| Table::load().ok())
        .as_ref()
        .map(|table| shape(words, table))
}

/// Who made the call: `OVERBRIDGE_CALLER` when a launcher names itself, the daemon when it runs an action, an agent under
/// Claude Code, else a person at a terminal (`interactive`) or a script.
fn caller(get: impl Fn(&str) -> Option<String>, interactive: bool) -> CallCaller {
    // a launcher's name is inherited by everything it starts, so an agent or the daemon's action fork wins over it
    let inherited = get("OVERBRIDGE_ACTION_LOCAL").is_some()
        || get("CLAUDECODE").is_some()
        || get("CLAUDE_CODE_ENTRYPOINT").is_some();
    if let Some(named) = get("OVERBRIDGE_CALLER")
        .filter(|name| is_word(name))
        .filter(|_| !inherited)
    {
        return match named.as_str() {
            "agent" => CallCaller::Agent,
            "human" => CallCaller::Human,
            "tui" => CallCaller::Tui,
            "gui" => CallCaller::Gui,
            "daemon" => CallCaller::Daemon,
            "script" => CallCaller::Script,
            _ => CallCaller::Unrecognized(named),
        };
    }
    if get("OVERBRIDGE_ACTION_LOCAL").is_some() {
        CallCaller::Daemon
    } else if get("CLAUDECODE").is_some() || get("CLAUDE_CODE_ENTRYPOINT").is_some() {
        CallCaller::Agent
    } else if interactive {
        CallCaller::Human
    } else {
        CallCaller::Script
    }
}

/// How an exit code reads: `124` and `137` are the check queue's time and stall kills.
#[must_use]
const fn outcome_of(exit: i32) -> CallOutcome {
    match exit {
        0 => CallOutcome::Ok,
        124 | 137 => CallOutcome::Timeout,
        _ => CallOutcome::Error,
    }
}

/// A finished call.
#[derive(Debug, Clone)]
struct Call {
    at: u64,
    ms: u64,
    surface: CallSurface,
    caller: CallCaller,
    ws: Option<String>,
    shape: Shape,
    route: Option<CallRoute>,
    /// The exit code; none when the process was replaced before it ended, and then `ms` is only the time to the replacement.
    exit: Option<i32>,
}

/// The row of `call`.
#[must_use]
fn record(call: Call) -> CallRecord {
    CallRecord {
        at: call.at,
        ms: Number::from(call.ms),
        surface: call.surface,
        caller: call.caller,
        ws: call.ws,
        cmd: call.shape.cmd,
        flags: call.shape.flags,
        argc: call.shape.argc,
        route: call.route,
        exit: call.exit.map(i64::from),
        outcome: call.exit.map(outcome_of),
        extra: serde_json::Map::new(),
    }
}

/// Append `record` as one line (a single `write` on an `O_APPEND` handle, so concurrent callers never interleave). Past
/// `max_bytes` the older half is dropped.
///
/// # Errors
/// Returns the I/O error when the directory cannot be created, the row cannot be written or the trimmed file cannot be rewritten.
fn append(meta: &Path, record: CallRecord, max_bytes: u64) -> io::Result<()> {
    let file = path(meta);
    if let Some(dir) = file.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut line = serde_json::to_string(&HistoryRecord::Call(Box::new(record)))?;
    line.push('\n');
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)?
        .write_all(line.as_bytes())?;

    if fs::metadata(&file)?.len() > max_bytes {
        let text = fs::read_to_string(&file)?;
        let lines: Vec<&str> = text.lines().filter(|left| !left.is_empty()).collect();
        let kept = lines.get(lines.len() / 2..).unwrap_or_default();
        let mut out = kept.join("\n");
        out.push('\n');
        ob_fs::write_atomic_mode(&file, out.as_bytes(), 0o600)?;
    }
    Ok(())
}

/// Set to the tool server's pid on the CLI it runs for a call, so the call is one row, not two. Only the server's direct child
/// honours it: whatever that child starts records its own calls.
pub const RECORDED_VAR: &str = "OVERBRIDGE_CALL_RECORDED";

/// Set to `off` to stop recording calls.
const SWITCH_VAR: &str = "OVERBRIDGE_CALLS";

/// Whether the tool server that set `var` is `parent`.
fn recorded_by(var: Option<&str>, parent: u32) -> bool {
    var.is_some_and(|text| text == parent.to_string())
}

/// A call of the CLI that has finished, as the process saw it.
#[derive(Debug, Clone)]
pub struct Finished<'a> {
    pub words: &'a [String],
    pub ws: Option<String>,
    pub at: u64,
    pub ms: u64,
    pub interactive: bool,
    pub route: Option<CallRoute>,
    pub exit: Option<i32>,
}

/// Append the row of a finished CLI call to the calls file of `meta`, unless its command is one of the unrecorded ones. A
/// failure changes nothing: the call's own exit code is the answer.
pub fn note(meta: &Path, get: impl Fn(&str) -> Option<String>, done: Finished<'_>) {
    // the tool server runs this CLI as a child and has already written the call's row
    if recorded_by(
        get(RECORDED_VAR).as_deref(),
        std::os::unix::process::parent_id(),
    ) || get(SWITCH_VAR).as_deref() == Some("off")
    {
        return;
    }
    if done
        .words
        .first()
        .is_none_or(|first| UNRECORDED.contains(&first.as_str()))
    {
        return;
    }
    let Some(shape) = shape_of(done.words) else {
        return;
    };
    let row = record(Call {
        at: done.at,
        ms: done.ms,
        surface: CallSurface::Cli,
        caller: caller(get, done.interactive),
        ws: done.ws,
        shape,
        route: done.route,
        exit: done.exit,
    });

    // a full disk cannot be reported anywhere, and the command already ran
    append(meta, row, CALLS_MAX_BYTES).unwrap_or_default();
}

/// Append the row of one tool call (`words` are the CLI words the tool runs, started `started` ago) of an agent's tool server.
pub fn note_mcp(
    meta: &Path,
    ws: Option<String>,
    words: &[String],
    started: std::time::Instant,
    exit: i32,
) {
    if std::env::var("OVERBRIDGE_CALLS").is_ok_and(|text| text == "off") {
        return;
    }
    let Some(shape) = shape_of(words) else {
        return;
    };
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        });
    let row = record(Call {
        at,
        ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        surface: CallSurface::Mcp,
        caller: CallCaller::Agent,
        ws,
        shape,
        route: None,
        exit: Some(exit),
    });

    // a full disk cannot be reported anywhere, and the call already ran
    append(meta, row, CALLS_MAX_BYTES).unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn table() -> Table {
        Table::load().expect("the committed table loads")
    }

    #[rstest]
    #[case("pr context app --pr 7 --fresh", &["pr", "context"], &["--pr", "--fresh"], 4)]
    #[case("status --all --json=1 --all", &["status"], &["--all", "--json"], 1)]
    #[case("check overbridge --quiet -- vitest run secret.ts", &["check"], &["--quiet"], 3)]
    #[case("top press x", &["top"], &[], 3)]
    #[case("--ws name status", &[], &["--ws"], 2)]
    #[case("PR-context", &[], &[], 1)]
    #[case("", &[], &[], 0)]
    fn the_shape_keeps_command_words_and_flag_names_only(
        #[case] line: &str,
        #[case] cmd: &[&str],
        #[case] flags: &[&str],
        #[case] argc: u64,
    ) {
        let got = shape(&words(line), &table());

        assert_eq!(got.cmd, cmd);
        assert_eq!(got.flags, flags);
        assert_eq!(got.argc, argc);
    }

    #[rstest]
    #[case(&[("OVERBRIDGE_CALLER", "tui")], true, CallCaller::Tui)]
    #[case(&[("OVERBRIDGE_CALLER", "Bad Name")], true, CallCaller::Human)]
    #[case(&[("OVERBRIDGE_CALLER", "mod")], true, CallCaller::Unrecognized("mod".to_owned()))]
    #[case(&[("OVERBRIDGE_ACTION_LOCAL", "1"), ("CLAUDECODE", "1")], true, CallCaller::Daemon)]
    #[case(&[("OVERBRIDGE_CALLER", "tui"), ("CLAUDECODE", "1")], true, CallCaller::Agent)]
    #[case(&[("CLAUDECODE", "1")], false, CallCaller::Agent)]
    #[case(&[], true, CallCaller::Human)]
    #[case(&[], false, CallCaller::Script)]
    fn the_caller_reads_the_environment_then_the_terminal(
        #[case] vars: &[(&str, &str)],
        #[case] interactive: bool,
        #[case] want: CallCaller,
    ) {
        let get = |key: &str| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        };

        assert_eq!(caller(get, interactive), want);
    }

    #[rstest]
    #[case(Some(0), r#"{"at":9,"argc":1,"caller":"agent","cmd":["status"],"exit":0,"flags":["--all"],"kind":"call","ms":40,"outcome":"ok","route":"rust","surface":"cli","ws":"w1"}"#)]
    #[case(Some(124), r#"{"at":9,"argc":1,"caller":"agent","cmd":["status"],"exit":124,"flags":["--all"],"kind":"call","ms":40,"outcome":"timeout","route":"rust","surface":"cli","ws":"w1"}"#)]
    #[case(None, r#"{"at":9,"argc":1,"caller":"agent","cmd":["status"],"flags":["--all"],"kind":"call","ms":40,"route":"rust","surface":"cli","ws":"w1"}"#)]
    fn a_call_is_one_line_in_the_calls_file(#[case] exit: Option<i32>, #[case] want: &str) {
        let meta = tempfile::tempdir().expect("a temp dir");
        let row = record(Call {
            at: 9,
            ms: 40,
            surface: CallSurface::Cli,
            caller: CallCaller::Agent,
            ws: Some("w1".to_owned()),
            shape: Shape {
                cmd: vec!["status".to_owned()],
                flags: vec!["--all".to_owned()],
                argc: 1,
            },
            route: Some(CallRoute::Rust),
            exit,
        });

        append(meta.path(), row, CALLS_MAX_BYTES).expect("appends");

        let text = fs::read_to_string(path(meta.path())).expect("reads");
        let got: serde_json::Value = serde_json::from_str(text.trim_end()).expect("one json line");
        let want: serde_json::Value = serde_json::from_str(want).expect("literal parses");
        assert_eq!(got, want);
    }

    #[test]
    fn past_the_cap_the_older_half_goes() {
        let meta = tempfile::tempdir().expect("a temp dir");
        let row = |at: u64| {
            record(Call {
                at,
                ms: 1,
                surface: CallSurface::Cli,
                caller: CallCaller::Script,
                ws: None,
                shape: Shape::default(),
                route: None,
                exit: None,
            })
        };

        for at in 1..=4 {
            append(meta.path(), row(at), 200).expect("appends");
        }

        let text = fs::read_to_string(path(meta.path())).expect("reads");
        let kept: Vec<u64> = text
            .lines()
            .map(|left| {
                serde_json::from_str::<serde_json::Value>(left).expect("json")["at"]
                    .as_u64()
                    .expect("at")
            })
            .collect();
        assert!(kept.first().copied() > Some(1));
        assert_eq!(kept.last().copied(), Some(4));
    }

    #[test]
    fn only_the_tool_servers_direct_child_skips_its_row() {
        assert!(recorded_by(Some("4242"), 4242));
        assert!(!recorded_by(Some("4242"), 7));
        assert!(!recorded_by(None, 4242));
    }
}
