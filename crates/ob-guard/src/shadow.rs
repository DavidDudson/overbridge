//! The shadow run: `ob guard-shadow --version <v> --ts allow|block [--reason <text>]` reads the hook payload on stdin,
//! decides it as the Rust guard would, and appends a record to `<meta>/guard-shadow/<ws>.jsonl` when its answer
//! differs from the TypeScript guard's. Matches write nothing. Nothing is printed and the exit code is always 0:
//! the TypeScript guard has already answered.

use std::io::Write;
use std::path::{Path, PathBuf};

use ob_proto::history::{HistoryRecord, HookImpl, HookName, HookOutcome, HookRecord};
use ob_proto::hook::HookInput;
use serde_json::{Number, Value, json};

use crate::config::{self, Sources};
use crate::paths::resolve;
use crate::refusals::CI_WAIT_REASON;
use crate::rules::{BASH_RULES, REVIEW_BLOCK};
use crate::tools::{Ctx, GhNudge, Verdict, check};

/// What the TypeScript guard answered, from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    pub version: String,
    pub block: bool,
    pub reason: Option<String>,
}

/// Read `--version`, `--ts` and `--reason`.
///
/// # Errors
/// A missing or unknown flag.
pub fn parse_args(args: &[String]) -> Result<Reported, String> {
    let (mut version, mut ts, mut reason) = (None, None, None);
    let mut it = args.iter();

    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;

        match flag.as_str() {
            "--version" => version = Some(value.clone()),
            "--ts" => ts = Some(value.clone()),
            "--reason" => reason = Some(value.clone()),
            other => return Err(format!("unknown flag {other}")),
        }
    }

    let block = match ts.as_deref() {
        Some("allow") => false,
        Some("block") => true,
        _ => return Err("--ts takes allow or block".to_owned()),
    };

    Ok(Reported {
        version: version.ok_or("--version is required")?,
        block,
        reason,
    })
}

/// Variable lookups, so a test needs no process environment.
pub trait Vars {
    fn get(&self, key: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> Vars for F {
    fn get(&self, key: &str) -> Option<String> {
        self(key)
    }
}

/// How one comparison ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Rust does not judge this call (the orchestrator, the ship-ask rule, a Bash rule that needs state Rust does not read, a legacy variable).
    Skipped(&'static str),
    Matched,
    /// The record to write.
    Mismatch(Value),
}

/// What one compared call was, for the timing record: Rust's own answer to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub ws: String,
    pub tool: String,
    pub block: bool,
}

/// A stable id for the rule behind a block reason, so a mismatch names the rule and never the command it quotes: the
/// index of the `BASH_RULES` entry that wrote the reason, a fixed name for the other known reasons, else `other`.
#[must_use]
pub fn rule_id(reason: &str) -> String {
    if let Some(i) = BASH_RULES.iter().position(|(_, r)| r == reason) {
        return format!("bash-text-{i}");
    }

    let named = [
        (REVIEW_BLOCK, "review-gh-write"),
        (CI_WAIT_REASON, "ci-wait"),
    ];

    if let Some((_, id)) = named.iter().find(|(r, _)| *r == reason) {
        return (*id).to_owned();
    }

    let needles = [
        ("outside workspace", "outside-workspace"),
        ("managed by overbridge", "managed-config"),
        ("internal error, blocking to be safe", "config-error"),
        ("cannot read this agy", "unreadable-call"),
    ];

    needles
        .iter()
        .find(|(n, _)| reason.contains(n))
        .map_or("other", |(_, id)| id)
        .to_owned()
}

fn answer(block: bool, reason: Option<&str>) -> Value {
    if block {
        json!({ "verdict": "block", "reason": reason.unwrap_or_default() })
    } else {
        json!({ "verdict": "allow" })
    }
}

/// The workspaces root: `OVERBRIDGE_ROOT` or `~/workspaces`, symlinks resolved when it exists.
pub(crate) fn root_of(vars: &dyn Vars, home: &Path) -> PathBuf {
    let dir = vars
        .get("OVERBRIDGE_ROOT")
        .map_or_else(|| home.join("workspaces"), PathBuf::from);
    let dir = resolve(&std::env::current_dir().unwrap_or_default(), &dir);

    std::fs::canonicalize(&dir).unwrap_or(dir)
}

/// `workspaceOf`: the first folder of `dir` under `root`, unless it is hidden.
pub(crate) fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// Whether `ws` is a review environment: its state entry has a `review` key. A state file that cannot be used counts as
/// one for a workspace named like one, so the guard fails closed where it matters.
pub(crate) fn is_review(meta: &Path, ws: &str) -> bool {
    let by_name = ws.starts_with("review-");
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return by_name,
    };
    let Ok(Value::Object(state)) = serde_json::from_str::<Value>(&text) else {
        return by_name;
    };
    let Some(Value::Object(workspaces)) = state.get("workspaces") else {
        return by_name;
    };

    workspaces
        .get(ws)
        .and_then(Value::as_object)
        .is_some_and(|w| w.contains_key("review"))
}

/// Whether session `key` has a tool server running (`mcpLoaded`): its `.mcp` marker names a live process. Without `/proc` a marker is
/// taken as live.
pub(crate) fn mcp_loaded(meta: &Path, key: &str) -> bool {
    let pid = std::fs::read_to_string(meta.join("agent").join(format!("{key}.mcp")))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("pid").and_then(Value::as_u64));
    let proc = Path::new("/proc");

    pid.is_some_and(|pid| !proc.exists() || proc.join(pid.to_string()).exists())
}

/// The repos `ws` holds (`reposOf`): the keys of its state entry's `repos`; `None` when the state cannot be read.
pub(crate) fn repos_of(meta: &Path, ws: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(meta.join("state.json")).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;

    Some(
        state
            .get("workspaces")?
            .get(ws)
            .and_then(|w| w.get("repos"))
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |repos| repos.keys().cloned().collect()),
    )
}

/// Decide `payload` as the Rust guard would and compare it with `reported`.
///
/// # Errors
/// A payload that is not a hook input; the caller records nothing for it.
pub fn compare(
    payload: &str,
    reported: &Reported,
    vars: &dyn Vars,
    now_ms: u128,
) -> Result<Outcome, String> {
    compare_seen(payload, reported, vars, now_ms).map(|(outcome, _)| outcome)
}

/// [`compare`], and what Rust answered when it judged the call (`None` when it did not).
///
/// # Errors
/// A payload that is not a hook input; the caller records nothing for it.
pub fn compare_seen(
    payload: &str,
    reported: &Reported,
    vars: &dyn Vars,
    now_ms: u128,
) -> Result<(Outcome, Option<Seen>), String> {
    let input: HookInput = serde_json::from_str(payload).map_err(|e| format!("payload: {e}"))?;
    let legacy_only = |new: &str, old: &str| vars.get(new).is_none() && vars.get(old).is_some();

    if legacy_only("OVERBRIDGE_ROOT", "WS_ROOT") || legacy_only("OVERBRIDGE_NAME", "WS_NAME") {
        return Ok((Outcome::Skipped("legacy variable"), None));
    }

    let named = vars.get("OVERBRIDGE_NAME").filter(|n| !n.is_empty());

    if vars.get("OVERBRIDGE_TAB").is_some_and(|t| !t.is_empty()) && named.is_none() {
        return Ok((Outcome::Skipped("orchestrator"), None));
    }

    let home = PathBuf::from(vars.get("HOME").ok_or("HOME is not set")?);
    let root = root_of(vars, &home);
    let cwd = input
        .agent_cwd
        .clone()
        .or_else(|| input.cwd.clone())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    let Some(ws) = named.or_else(|| cwd.as_deref().and_then(|c| workspace_of(&root, c))) else {
        // outside every workspace nothing is judged: the call is neither a rule's match nor counted toward the gate
        return Ok((
            compared(&input, reported, &Verdict::Allow, "", now_ms),
            None,
        ));
    };
    let meta = root.join(".overbridge");
    let cache = meta.join("guard-config.json");
    let config_file = root.join("config.yml");
    let sources = Sources {
        cache: &cache,
        config: &config_file,
        version: &reported.version,
        no_cache: vars
            .get("OVERBRIDGE_NO_GUARD_CACHE")
            .is_some_and(|v| !v.is_empty()),
    };

    // an unreadable config fails closed, as the TypeScript guard does
    let verdict = match config::load(&sources) {
        Ok(cfg) => {
            let review = is_review(&meta, &ws);
            let ship_ask = input.tool_name.as_deref() == Some("AskUserQuestion")
                && cfg.local_review
                && !review
                && crate::ship_ask::ship_ask_for(&root, &meta, &ws);
            let ctx = Ctx {
                root,
                ws: ws.clone(),
                home,
                read_paths: cfg.read_paths,
                read_root_config: cfg.read_root_config,
                review,
                deny: cfg.deny,
                require_check: cfg.require_check,
                require_check_scripts: cfg.require_check_scripts,
                check_wake: cfg.check_wake,
                repos: repos_of(&meta, &ws),
                native: cfg.native,
                native_allow: cfg.native_allow,
                native_loaded: mcp_loaded(&meta, &ws),
                // the TypeScript guard has already written its record of this read: judging it again would see its own call as the second
                gh_nudge: if cfg.gh_nudge {
                    GhNudge::Unrecorded
                } else {
                    GhNudge::Off
                },
                ship_ask,
                agent: crate::tools::Agent::Claude,
            };

            check(&input, &ctx)
        }
        Err(e) => Verdict::Block(format!("internal error, blocking to be safe: {e}")),
    };

    let seen = (!matches!(verdict, Verdict::Deferred(_))).then(|| Seen {
        ws: ws.clone(),
        tool: tool_of(&input),
        block: matches!(verdict, Verdict::Block(_)),
    });

    Ok((compared(&input, reported, &verdict, &ws, now_ms), seen))
}

fn tool_of(input: &HookInput) -> String {
    input.tool_name.clone().unwrap_or_default()
}

/// What the comparison keeps of a Bash block's reason, which quotes the command: FNV-1a 64 over its bytes, as `bashReasonKey` in
/// `src/guard-shadow.ts` computes it.
fn reason_key(reason: &str) -> String {
    let h = reason.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });

    format!("key:{h:016x}")
}

fn compared(
    input: &HookInput,
    reported: &Reported,
    verdict: &Verdict,
    ws: &str,
    now_ms: u128,
) -> Outcome {
    let bash = input.tool_name.as_deref() == Some("Bash");
    let (block, reason) = match verdict {
        Verdict::Deferred(why) => return Outcome::Skipped(why),
        Verdict::Allow | Verdict::Advice(_) => (false, None),
        Verdict::Block(r) if bash => (true, Some(reason_key(r))),
        Verdict::Block(r) => (true, Some(r.clone())),
    };
    // the rule of the side that blocked: Rust's, else TypeScript's (a Bash reason reaches us only as its key)
    let rule = match verdict {
        Verdict::Block(r) => rule_id(r),
        _ if bash => "bash-ts-only".to_owned(),
        _ => rule_id(reported.reason.as_deref().unwrap_or_default()),
    };
    let reason = reason.as_deref();
    let kind = if block != reported.block {
        "verdict"
    } else if block && reason != reported.reason.as_deref() {
        "reason"
    } else {
        return Outcome::Matched;
    };

    Outcome::Mismatch(json!({
        "at": u64::try_from(now_ms).unwrap_or(u64::MAX),
        "ws": ws,
        "tool": input.tool_name.as_deref().unwrap_or(""),
        "kind": kind,
        "rule": rule,
        "ts": answer(reported.block, reported.reason.as_deref()),
        "rust": answer(block, reason),
    }))
}

/// A file past this size takes no more records: a rule the port gets wrong would otherwise write one line per call for as long as shadow stays on.
const MAX_LOG_BYTES: u64 = 1 << 20;

/// The file stem for `ws`: a name with a path separator or `..` is not a workspace name, so it is `unbound`.
fn log_name(ws: &str) -> &str {
    if ws.is_empty() || ws.contains('/') || ws.contains("..") {
        "unbound"
    } else {
        ws
    }
}

/// Append `record` to `<meta>/guard-shadow/<ws>.jsonl` (0600, in a 0700 folder), unless the file has reached its size cap.
///
/// # Errors
/// The folder or the file cannot be written.
pub fn append(meta: &Path, record: &Value) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let ws = log_name(record.get("ws").and_then(Value::as_str).unwrap_or_default());
    let dir = meta.join("guard-shadow");

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;

    let file = dir.join(format!("{ws}.jsonl"));

    if std::fs::metadata(&file).is_ok_and(|m| m.len() >= MAX_LOG_BYTES) {
        return Ok(());
    }

    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?;

    // one write, so concurrent shadow runs interleave whole lines
    out.write_all(format!("{record}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Record that a shadow run failed (`kind: "error"`), so an empty folder means the two guards agreed and not that Rust never ran.
/// Best effort: when even this cannot be written there is nowhere left to say so.
pub fn record_error(vars: &dyn Vars, error: &str, now_ms: u128) {
    let Some(home) = vars.get("HOME") else { return };
    let root = root_of(vars, Path::new(&home));
    let record = json!({
        "at": u64::try_from(now_ms).unwrap_or(u64::MAX),
        "ws": vars.get("OVERBRIDGE_NAME").unwrap_or_default(),
        "kind": "error",
        "error": error,
    });

    drop(append(&root.join(".overbridge"), &record));
}

/// The whole run for this process: `args` after `guard-shadow`, the payload from `stdin`.
///
/// # Errors
/// Bad arguments or payload, or a record that cannot be written; the caller exits 0 whatever happens.
pub fn run(args: &[String], stdin: &str, vars: &dyn Vars, now_ms: u128) -> Result<Outcome, String> {
    run_timed(args, stdin, vars, now_ms, None)
}

/// [`run`], plus with `elapsed_ms` (read after the comparison) a run-log line and an `impl: rust` timing record per call Rust judged.
///
/// # Errors
/// Bad arguments or payload, or a record that cannot be written.
pub fn run_timed(
    args: &[String],
    stdin: &str,
    vars: &dyn Vars,
    now_ms: u128,
    elapsed_ms: Option<&dyn Fn() -> f64>,
) -> Result<Outcome, String> {
    let reported = parse_args(args)?;
    let (outcome, seen) = compare_seen(stdin, &reported, vars, now_ms)?;
    let meta = root_of(
        vars,
        &PathBuf::from(vars.get("HOME").ok_or("HOME is not set")?),
    )
    .join(".overbridge");

    if let Outcome::Mismatch(record) = &outcome {
        append(&meta, record)?;
    }

    if let (Some(seen), Some(elapsed)) = (seen, elapsed_ms) {
        append_run(&meta, &seen.ws, now_ms)?;
        append_timing(&meta, &seen, now_ms, elapsed())?;
    }

    Ok(outcome)
}

/// The run log of a workspace keeps about this many bytes: past it the older half is dropped.
const MAX_RUNS_BYTES: u64 = 1 << 20;

/// Count one compared call: append its time to `<meta>/guard-shadow/<ws>.runs`, a file of its own because the hook timing
/// files are trimmed by the TypeScript hooks to a day or so of calls on a busy workspace, which would keep the cutover gate's
/// seven days out of reach. Concurrent runs append whole lines; the trim replaces the file in one rename, so at worst a line
/// written during it is lost and the count errs low.
fn append_run(meta: &Path, ws: &str, now_ms: u128) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let dir = meta.join("guard-shadow");

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;

    let file = dir.join(format!("{}.runs", log_name(ws)));

    if std::fs::metadata(&file).is_ok_and(|m| m.len() >= MAX_RUNS_BYTES) {
        trim_runs(&file)?;
    }

    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?;

    out.write_all(format!("{now_ms}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Keep the newer half of the lines of `file`.
fn trim_runs(file: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;

    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let lines: Vec<&str> = text.lines().collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");
    let tmp = file.with_extension("runs.tmp");
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;

    out.write_all(format!("{kept}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// A hook timing file past this size takes no more records from here: the TypeScript guard trims it on its next write.
const MAX_TIMING_BYTES: u64 = 4 << 20;

fn round1(ms: f64) -> Number {
    Number::from_f64((ms * 10.0).round() / 10.0).unwrap_or_else(|| Number::from(0))
}

/// The `HookRecord` for one compared call.
fn timing_record(seen: &Seen, now_ms: u128, ms: f64) -> HookRecord {
    HookRecord {
        at: u64::try_from(now_ms).unwrap_or(u64::MAX),
        hook: HookName::Guard,
        event: "PreToolUse".to_owned(),
        tool: (!seen.tool.is_empty()).then(|| seen.tool.chars().take(80).collect()),
        ms: round1(ms),
        boot: Number::from(0),
        stages: [("compare".to_owned(), round1(ms))].into(),
        outcome: if seen.block {
            HookOutcome::Block
        } else {
            HookOutcome::Ok
        },
        impl_: Some(HookImpl::Rust),
        extra: serde_json::Map::new(),
    }
}

/// Append the record to `<meta>/hook-timing/<ws>.jsonl` (0600, in a 0700 folder).
fn append_timing(meta: &Path, seen: &Seen, now_ms: u128, ms: f64) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let dir = meta.join("hook-timing");

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;

    let file = ob_history::store::file_for(&dir, log_name(&seen.ws));

    if std::fs::metadata(&file).is_ok_and(|m| m.len() >= MAX_TIMING_BYTES) {
        return Ok(());
    }

    let line = serde_json::to_string(&HistoryRecord::Hook(Box::new(timing_record(
        seen, now_ms, ms,
    ))))
    .map_err(|e| format!("timing record: {e}"))?;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?;

    out.write_all(format!("{line}\n").as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn vars(root: &Path, extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let mut all: Vec<(String, String)> = vec![
            ("OVERBRIDGE_ROOT".into(), root.display().to_string()),
            ("HOME".into(), "/home/u".into()),
            ("OVERBRIDGE_NAME".into(), "ws1".into()),
        ];
        all.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );

        move |k| {
            all.iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        }
    }

    fn read_of(path: &str) -> String {
        serde_json::json!({ "hook_event_name": "PreToolUse", "cwd": "/x", "tool_name": "Read", "tool_input": { "file_path": path } }).to_string()
    }

    fn args(ts: &[&str]) -> Vec<String> {
        ["--version", "dev", "--ts"]
            .iter()
            .chain(ts)
            .map(|s| (*s).to_owned())
            .collect()
    }

    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("ws1")).unwrap();
        std::fs::write(root.join("config.yml"), "version: 1\n").unwrap();

        (dir, root)
    }

    fn records(root: &Path) -> Vec<Value> {
        let text = std::fs::read_to_string(root.join(".overbridge/guard-shadow/ws1.jsonl"))
            .unwrap_or_default();

        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn agreement_writes_nothing() {
        let (_dir, root) = root();
        let outside = read_of(&format!("{}/ws2/a", root.display()));
        let reason = format!(
            "{0}/ws2/a is outside workspace ws1; only {0}/ws1 is accessible",
            root.display()
        );

        let blocked = run(
            &args(&["block", "--reason", &reason]),
            &outside,
            &vars(&root, &[]),
            5,
        )
        .unwrap();
        let allowed = run(
            &args(&["allow"]),
            &read_of(&format!("{}/ws1/a", root.display())),
            &vars(&root, &[]),
            5,
        )
        .unwrap();

        assert_eq!(
            (blocked, allowed, records(&root)),
            (Outcome::Matched, Outcome::Matched, vec![])
        );
    }

    #[rstest::rstest]
    #[case::empty("", "key:cbf29ce484222325")]
    #[case::ascii("a", "key:af63dc4c8601ec8c")]
    #[case::two_bytes("é", "key:0ac21707b7181e01")]
    fn a_bash_reason_is_kept_as_a_key(#[case] reason: &str, #[case] key: &str) {
        assert_eq!(reason_key(reason), key);
    }

    #[rstest::rstest]
    #[case::outside(
        "Write on /w/ws2/a is outside workspace ws1 (/w/ws1)",
        "outside-workspace"
    )]
    #[case::read(
        "/w/ws2/a is outside workspace ws1; only /w/ws1 is accessible",
        "outside-workspace"
    )]
    #[case::managed("workspace .claude config is managed by overbridge", "managed-config")]
    #[case::config("internal error, blocking to be safe: bad", "config-error")]
    #[case::review(REVIEW_BLOCK, "review-gh-write")]
    #[case::ci(CI_WAIT_REASON, "ci-wait")]
    #[case::agy("overbridge cannot read this agy tool call", "unreadable-call")]
    #[case::unknown("something new", "other")]
    #[case::empty("", "other")]
    fn a_reason_has_a_stable_rule_id(#[case] reason: &str, #[case] id: &str) {
        assert_eq!(rule_id(reason), id);
    }

    #[test]
    fn a_bash_text_rule_is_named_by_its_index() {
        let (_, reason) = BASH_RULES.first().unwrap();

        assert_eq!(rule_id(reason), "bash-text-0");
    }

    #[test]
    fn a_bash_block_only_in_typescript_has_no_known_rule() {
        let (_dir, root) = root();
        let bash = serde_json::json!({ "cwd": "/x", "tool_name": "Bash", "tool_input": { "command": "ls" } }).to_string();

        run(
            &args(&["block", "--reason", "key:0000000000000000"]),
            &bash,
            &vars(&root, &[]),
            9,
        )
        .unwrap();

        assert_eq!(
            records(&root).first().map(|r| r["rule"].clone()),
            Some(serde_json::json!("bash-ts-only"))
        );
    }

    fn timing(root: &Path) -> Vec<Value> {
        let text = std::fs::read_to_string(root.join(".overbridge/hook-timing/ws1.jsonl"))
            .unwrap_or_default();

        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn every_compared_call_is_timed_as_a_rust_guard_run_and_a_skipped_one_is_not() {
        let (_dir, root) = root();
        let inside = read_of(&format!("{}/ws1/a", root.display()));
        let outside = read_of(&format!("{}/ws2/a", root.display()));
        let v = vars(&root, &[]);
        let orchestrator = vars(
            &root,
            &[("OVERBRIDGE_NAME", ""), ("OVERBRIDGE_TAB", "orch")],
        );

        run_timed(&args(&["allow"]), &inside, &v, 100, Some(&|| 1.26)).unwrap();
        run_timed(&args(&["allow"]), &outside, &v, 200, Some(&|| 2.0)).unwrap();
        run_timed(
            &args(&["allow"]),
            &inside,
            &orchestrator,
            300,
            Some(&|| 3.0),
        )
        .unwrap();

        assert_eq!(
            timing(&root),
            vec![
                serde_json::json!({ "kind": "hook", "at": 100, "hook": "guard", "event": "PreToolUse", "tool": "Read", "ms": 1.3, "boot": 0, "stages": { "compare": 1.3 }, "outcome": "ok", "impl": "rust" }),
                serde_json::json!({ "kind": "hook", "at": 200, "hook": "guard", "event": "PreToolUse", "tool": "Read", "ms": 2.0, "boot": 0, "stages": { "compare": 2.0 }, "outcome": "block", "impl": "rust" }),
            ]
        );
    }

    fn runs(root: &Path) -> String {
        std::fs::read_to_string(root.join(".overbridge/guard-shadow/ws1.runs")).unwrap_or_default()
    }

    #[test]
    fn compared_calls_are_counted_in_a_log_of_their_own() {
        let (_dir, root) = root();
        let v = vars(&root, &[]);
        let at_100 = read_of(&format!("{}/ws1/a", root.display()));

        run_timed(&args(&["allow"]), &at_100, &v, 100, Some(&|| 1.0)).unwrap();
        run_timed(&args(&["allow"]), &at_100, &v, 250, Some(&|| 1.0)).unwrap();
        run_timed(
            &args(&["allow"]),
            &read_of("/x"),
            &vars(&root, &[("OVERBRIDGE_NAME", "")]),
            300,
            Some(&|| 1.0),
        )
        .unwrap();

        assert_eq!(
            runs(&root),
            "100\n250\n",
            "a call outside every workspace is not counted"
        );
        assert_eq!(timing(&root).len(), 2);
    }

    #[test]
    fn the_run_log_drops_its_older_half_past_the_cap() {
        let (_dir, root) = root();
        let file = root.join(".overbridge/guard-shadow/ws1.runs");
        let old = "0000000\n".repeat(usize::try_from(MAX_RUNS_BYTES).unwrap() / 8);

        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &old).unwrap();
        run_timed(
            &args(&["allow"]),
            &read_of(&format!("{}/ws1/a", root.display())),
            &vars(&root, &[]),
            9,
            Some(&|| 1.0),
        )
        .unwrap();

        let kept: Vec<String> = runs(&root).lines().map(str::to_owned).collect();
        let total = old.lines().count();

        assert_eq!(kept.len(), total - total / 2 + 1);
        assert_eq!(
            (kept.first().cloned(), kept.last().cloned()),
            (Some("0000000".to_owned()), Some("9".to_owned()))
        );
    }

    #[test]
    fn a_full_timing_file_takes_no_more_records_and_one_just_under_the_cap_takes_one() {
        let (_dir, root) = root();
        let file = root.join(".overbridge/hook-timing/ws1.jsonl");
        let call = read_of(&format!("{}/ws1/a", root.display()));
        let go = || {
            run_timed(
                &args(&["allow"]),
                &call,
                &vars(&root, &[]),
                9,
                Some(&|| 1.0),
            )
            .unwrap()
        };
        let cap = usize::try_from(MAX_TIMING_BYTES).unwrap();

        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, vec![b'x'; cap]).unwrap();
        go();
        assert_eq!(std::fs::metadata(&file).unwrap().len(), MAX_TIMING_BYTES);

        std::fs::write(&file, vec![b'x'; cap - 1]).unwrap();
        go();
        assert!(std::fs::metadata(&file).unwrap().len() > MAX_TIMING_BYTES);
    }

    #[test]
    fn a_non_bash_block_only_in_typescript_takes_typescripts_rule() {
        let (_dir, root) = root();

        run(
            &args(&["block", "--reason", "x is outside workspace ws1"]),
            &read_of(&format!("{}/ws1/a", root.display())),
            &vars(&root, &[]),
            9,
        )
        .unwrap();

        assert_eq!(
            records(&root).first().map(|r| r["rule"].clone()),
            Some(serde_json::json!("outside-workspace"))
        );
    }

    #[test]
    fn a_run_without_a_clock_writes_no_timing() {
        let (_dir, root) = root();

        run(&args(&["allow"]), &read_of("/x/a"), &vars(&root, &[]), 1).unwrap();

        assert_eq!(timing(&root), Vec::<Value>::new());
    }

    #[test]
    fn a_bash_mismatch_records_no_command_text() {
        let (_dir, root) = root();
        let bash = serde_json::json!({ "cwd": "/x", "tool_name": "Bash", "tool_input": { "command": "git switch secret-branch" } }).to_string();

        run(&args(&["allow"]), &bash, &vars(&root, &[]), 9).unwrap();

        let got = records(&root);
        let text = serde_json::to_string(&got).unwrap();

        assert_eq!(got.len(), 1, "{text}");
        assert!(!text.contains("secret-branch"), "{text}");
        assert!(
            got.first()
                .and_then(|r| r["rust"]["reason"].as_str())
                .is_some_and(|r| r.starts_with("key:")),
            "{text}"
        );
    }

    #[test]
    fn a_different_verdict_or_reason_is_recorded_in_the_meta_dir() {
        let (_dir, root) = root();
        let outside = read_of(&format!("{}/ws2/a", root.display()));

        run(&args(&["allow"]), &outside, &vars(&root, &[]), 7).unwrap();
        run(
            &args(&["block", "--reason", "other words"]),
            &outside,
            &vars(&root, &[]),
            8,
        )
        .unwrap();

        let got = records(&root);
        let reason = format!(
            "{0}/ws2/a is outside workspace ws1; only {0}/ws1 is accessible",
            root.display()
        );

        assert_eq!(
            got,
            vec![
                serde_json::json!({ "at": 7, "ws": "ws1", "tool": "Read", "kind": "verdict", "rule": "outside-workspace", "ts": { "verdict": "allow" }, "rust": { "verdict": "block", "reason": reason } }),
                serde_json::json!({ "at": 8, "ws": "ws1", "tool": "Read", "kind": "reason", "rule": "outside-workspace", "ts": { "verdict": "block", "reason": "other words" }, "rust": { "verdict": "block", "reason": reason } }),
            ]
        );
    }

    #[test]
    fn an_invalid_root_config_blocks_so_a_ts_allow_is_a_mismatch() {
        let (_dir, root) = root();
        std::fs::write(root.join("config.yml"), "guard: [broken").unwrap();

        run(&args(&["allow"]), &read_of("/x/a"), &vars(&root, &[]), 1).unwrap();

        let got = records(&root);

        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            got.first().and_then(|r| r["rust"]["verdict"].as_str()),
            Some("block")
        );
    }

    #[test]
    fn the_ask_tool_is_judged_and_the_orchestrator_is_skipped() {
        let (_dir, root) = root();
        let ask =
            serde_json::json!({ "cwd": "/x", "tool_name": "AskUserQuestion", "tool_input": {} })
                .to_string();
        let skipped = |payload: &str, extra: &[(&str, &str)]| {
            compare(
                payload,
                &parse_args(&args(&["allow"])).unwrap(),
                &vars(&root, extra),
                1,
            )
            .unwrap()
        };

        assert_eq!(skipped(&ask, &[]), Outcome::Matched);
        assert_eq!(
            skipped(
                &read_of("/x"),
                &[("OVERBRIDGE_NAME", ""), ("OVERBRIDGE_TAB", "orch")]
            ),
            Outcome::Skipped("orchestrator")
        );
    }

    #[test]
    fn a_call_outside_any_workspace_is_allowed() {
        let (_dir, root) = root();
        let got = compare(
            &read_of("/x"),
            &parse_args(&args(&["allow"])).unwrap(),
            &vars(&root, &[("OVERBRIDGE_NAME", "")]),
            1,
        )
        .unwrap();

        assert_eq!(got, Outcome::Matched);
    }

    #[test]
    fn a_review_workspace_is_read_from_the_state_file() {
        let (_dir, root) = root();
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let meta = root.join(".overbridge");

        assert!(!is_review(&meta, "ws1"), "no state file");

        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"ws1":{"review":{}},"ws2":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            (is_review(&meta, "ws1"), is_review(&meta, "ws2")),
            (true, false)
        );

        std::fs::write(meta.join("state.json"), "{broken").unwrap();
        assert_eq!(
            (is_review(&meta, "review-x"), is_review(&meta, "ws1")),
            (true, false)
        );
    }

    #[test]
    fn bad_arguments_are_errors() {
        assert!(parse_args(&[]).is_err(), "no flags");
        assert!(
            parse_args(&[
                "--ts".into(),
                "maybe".into(),
                "--version".into(),
                "v".into()
            ])
            .is_err(),
            "bad verdict"
        );
        assert!(
            parse_args(&["--nope".into(), "x".into()]).is_err(),
            "unknown flag"
        );
    }

    #[test]
    fn the_workspace_comes_from_the_folder_when_no_name_is_set() {
        let (_dir, root) = root();
        let no_name = |cwd: &str| {
            let payload = serde_json::json!({ "cwd": cwd, "tool_name": "Read", "tool_input": { "file_path": "/elsewhere/a" } }).to_string();

            compare(
                &payload,
                &parse_args(&args(&["allow"])).unwrap(),
                &vars(&root, &[("OVERBRIDGE_NAME", "")]),
                1,
            )
            .unwrap()
        };
        let under = |p: &str| root.join(p).display().to_string();

        assert_eq!(
            workspace_of(&root, &root.join("ws1/app")),
            Some("ws1".to_owned())
        );
        assert_eq!(workspace_of(&root, &root.join(".overbridge/x")), None);
        assert_eq!(workspace_of(&root, Path::new("/elsewhere")), None);
        assert_eq!(
            no_name(&under("ws1/app")),
            Outcome::Matched,
            "a call in ws1 is judged and allowed"
        );
        assert_eq!(
            no_name("/elsewhere"),
            Outcome::Matched,
            "outside every workspace nothing is judged"
        );
    }

    #[test]
    fn a_legacy_variable_is_skipped_and_odd_names_are_unbound() {
        let (_dir, root) = root();
        let legacy = compare(
            &read_of("/x"),
            &parse_args(&args(&["allow"])).unwrap(),
            &vars(&root, &[("WS_NAME", "a"), ("OVERBRIDGE_NAME", "")]),
            1,
        );

        assert_eq!(
            legacy,
            Ok(Outcome::Matched),
            "an empty OVERBRIDGE_NAME is set, so it is not legacy-only"
        );

        let ws_name_only = |key: &str| (key == "WS_NAME").then(|| "x".to_owned());
        assert_eq!(
            compare(
                &read_of("/x"),
                &parse_args(&args(&["allow"])).unwrap(),
                &ws_name_only,
                1
            ),
            Ok(Outcome::Skipped("legacy variable"))
        );

        let meta = root.join(".overbridge");
        append(&meta, &serde_json::json!({ "ws": "../x" })).unwrap();
        append(&meta, &serde_json::json!({ "ws": "" })).unwrap();

        assert_eq!(
            std::fs::read_to_string(meta.join("guard-shadow/unbound.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[test]
    fn a_failed_run_leaves_an_error_record_and_a_full_log_takes_no_more() {
        let (_dir, root) = root();

        record_error(&vars(&root, &[]), "payload: bad", 3);

        assert_eq!(
            records(&root),
            vec![
                serde_json::json!({ "at": 3, "ws": "ws1", "kind": "error", "error": "payload: bad" })
            ]
        );

        let log = root.join(".overbridge/guard-shadow/ws1.jsonl");
        std::fs::write(&log, vec![b'x'; usize::try_from(MAX_LOG_BYTES).unwrap()]).unwrap();
        append(
            &root.join(".overbridge"),
            &serde_json::json!({ "ws": "ws1" }),
        )
        .unwrap();

        assert_eq!(std::fs::metadata(&log).unwrap().len(), MAX_LOG_BYTES);
    }
}
