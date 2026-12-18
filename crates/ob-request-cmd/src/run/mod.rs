//! The trusted runner: runs a stored request's argv with no shell, a scrubbed environment, a validated folder, a timeout and capped, redacted
//! output. It runs in the process of whoever approved (src/request-run.ts), judges the request again at run time and trusts nothing in the file
//! but what its digest covers.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_request_policy::{PolicyCtx, Verdict, classify, within};
use regex::Regex;
use serde_json::json;

use crate::history::{self, Event};
use crate::redact::{nocase, redact_output};
use crate::store::{
    Finished, Limits, Record, Status, add_grant, argv_key_of, audit, read_request, transition,
};

/// The environment of a request's process.
pub(crate) type RequestEnv = BTreeMap<String, String>;

#[cfg(test)]
pub(crate) mod testkit;
#[cfg(test)]
mod tests;

/// How a request was approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Once,
    Workspace,
    /// The root config's `request.allow` lists this argv.
    Allowed,
}

impl Decision {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Workspace => "workspace",
            Self::Allowed => "allowed",
        }
    }
}

/// What to spawn.
#[derive(Debug)]
pub(crate) struct ExecInput {
    /// The real file to run.
    pub(crate) program: String,
    /// What it is called as: a multi-call binary dispatches on it.
    pub(crate) name: String,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: String,
    pub(crate) env: RequestEnv,
    pub(crate) timeout_ms: i64,
    pub(crate) output_bytes: usize,
}

/// The facts a run reads and the two things a test replaces: the spawn and the repository's own git config keys.
pub(crate) struct RunCtx<'a> {
    pub(crate) root: &'a str,
    pub(crate) meta: &'a Path,
    pub(crate) home: &'a str,
    pub(crate) env: &'a dyn Fn(&str) -> Option<String>,
    /// Resolves symlinks.
    pub(crate) real: &'a dyn Fn(&str) -> String,
    /// Variable names the root config lets through the scrub (request.env).
    pub(crate) pass_env: &'a [String],
    pub(crate) output_bytes: usize,
    pub(crate) grant_ms: i64,
    /// The folder the command was run from, symlinks resolved.
    pub(crate) cwd: &'a str,
    /// What the store caps.
    pub(crate) limits: Limits,
    /// The longest a command may run, in seconds (`request.timeoutSeconds`).
    pub(crate) timeout_seconds: i64,
    /// Commands the root config lets run with no one to ask (`request.allow`).
    pub(crate) allow: &'a [Vec<String>],
    /// A new request id.
    pub(crate) new_id: &'a dyn Fn() -> String,
    pub(crate) exec: &'a dyn Fn(&ExecInput) -> Finished,
    pub(crate) config_keys: &'a dyn Fn(&str, &str, &RequestEnv) -> Vec<String>,
}

fn is_dir(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|found| found.is_dir())
}

fn is_file(path: &str) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
        && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

/// PATH entries that are absolute and outside the workspaces.
pub(crate) fn safe_path(path: Option<&str>, root: &str) -> Vec<String> {
    path.unwrap_or_default()
        .split(':')
        .filter(|dir| dir.starts_with('/') && !within(dir, root))
        .map(str::to_owned)
        .collect()
}

/// The real file name runs: an absolute path, or the first executable on dirs. A relative path with a slash never resolves.
pub(crate) fn resolve_program(
    name: &str,
    dirs: &[String],
    real: &dyn Fn(&str) -> String,
) -> Option<String> {
    if name.contains('/') {
        return (name.starts_with('/') && is_file(name)).then(|| real(name));
    }

    dirs.iter()
        .map(|dir| format!("{}/{name}", dir.trim_end_matches('/')))
        .find(|candidate| is_file(candidate))
        .map(|found| real(&found))
}

const KEEP: [&str; 7] = [
    "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TZ",
];

/// Git settings that run a program, forced off through `GIT_CONFIG_*` so the repository's own config cannot set them.
const GIT_HARDENING: [(&str, &str); 12] = [
    ("core.fsmonitor", "false"),
    ("core.hooksPath", "/dev/null"),
    ("core.pager", "cat"),
    ("core.sshCommand", "ssh"),
    ("core.askPass", ""),
    ("diff.external", ""),
    ("gpg.program", "gpg"),
    ("protocol.ext.allow", "never"),
    ("credential.helper", ""),
    ("core.alternateRefsCommand", ""),
    ("core.editor", "true"),
    ("sequence.editor", "true"),
];

/// The environment a request runs in: a few identity variables, a PATH without workspace folders, and nothing else the approver's shell holds.
pub(crate) fn scrubbed_env(ctx: &RunCtx<'_>, ws: &str) -> RequestEnv {
    let mut out = RequestEnv::new();

    for key in KEEP
        .iter()
        .copied()
        .chain(ctx.pass_env.iter().map(String::as_str))
    {
        if let Some(value) = (ctx.env)(key) {
            out.insert(key.to_owned(), value);
        }
    }
    let fixed = [
        (
            "PATH",
            safe_path((ctx.env)("PATH").as_deref(), ctx.root).join(":"),
        ),
        ("TMPDIR", format!("{}/tmp/{ws}", ctx.meta.display())),
        ("TERM", "dumb".to_owned()),
        ("NO_COLOR", "1".to_owned()),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
        ("GIT_PAGER", "cat".to_owned()),
        ("GIT_EDITOR", "true".to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ("PAGER", "cat".to_owned()),
        ("GIT_CONFIG_COUNT", GIT_HARDENING.len().to_string()),
    ];

    for (key, value) in fixed {
        out.insert(key.to_owned(), value);
    }

    for (at, (key, value)) in GIT_HARDENING.iter().enumerate() {
        out.insert(format!("GIT_CONFIG_KEY_{at}"), (*key).to_owned());
        out.insert(format!("GIT_CONFIG_VALUE_{at}"), (*value).to_owned());
    }

    out
}

/// The policy's view of workspace `ws` and its folder `cwd`.
fn with_policy<Out>(
    (ws, cwd): (&str, &str),
    ctx: &RunCtx<'_>,
    resolved: Option<&str>,
    then: impl FnOnce(&PolicyCtx<'_>) -> Out,
) -> Out {
    let meta = ctx.meta.to_string_lossy();
    let ws_dir = (ctx.real)(&format!("{}/{ws}", ctx.root));
    let tmp = format!("{meta}/tmp/{ws}");

    then(&PolicyCtx {
        home: ctx.home,
        root: ctx.root,
        meta: &meta,
        ws_dir: &ws_dir,
        tmp: &tmp,
        cwd,
        real: ctx.real,
        resolved,
    })
}

/// The verdict on an argv the way it is judged at submit and at run time.
pub(crate) fn judge(
    (ws, cwd): (&str, &str),
    argv: &[String],
    ctx: &RunCtx<'_>,
    program: &str,
) -> Verdict {
    with_policy((ws, cwd), ctx, Some(program), |policy| {
        classify(argv, policy)
    })
}

/// What a request may do now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    Run { program: String },
    Stop { manual: bool, reason: String },
}

fn deny(reason: impl Into<String>) -> Plan {
    Plan::Stop {
        manual: false,
        reason: reason.into(),
    }
}

/// Repository config keys that run a program under an ordinary git status, diff, add or fetch: the agent can write them.
static GIT_RUNNING_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let any = r"[^\n\r\x{2028}\x{2029}]";
    let word = |text: &str| text.split('.').map(nocase).collect::<Vec<_>>().join(r"\.");
    let alt = |words: &[&str]| {
        format!(
            "(?:{})",
            words
                .iter()
                .map(|text| nocase(text))
                .collect::<Vec<_>>()
                .join("|")
        )
    };
    let pattern = [
        format!(
            r"{}\.{any}+\.{}",
            nocase("filter"),
            alt(&["clean", "smudge", "process"])
        ),
        format!(
            r"{}\.{any}+\.{}",
            nocase("diff"),
            alt(&["textconv", "command"])
        ),
        format!(
            r"{}\.{any}+\.{}",
            nocase("merge"),
            alt(&["driver", "recursive"])
        ),
        format!(r"{}\.{any}*{}", nocase("credential"), nocase("helper")),
        word("core.alternaterefscommand"),
        format!(
            r"{}\.{any}+\.{}",
            nocase("remote"),
            alt(&["uploadpack", "receivepack", "vcs"])
        ),
        format!(r"{}\.{any}+\.{}", nocase("submodule"), nocase("update")),
        word("include.path"),
        format!(r"{}\.{any}+\.{}", nocase("includeif"), nocase("path")),
    ]
    .join("|");

    Regex::new(&format!(r"^(?:{pattern})\z")).ok()
});

/// The names of the repository's own config keys, from git itself.
pub(crate) fn local_config_keys(git: &str, cwd: &str, env: &RequestEnv) -> Vec<String> {
    ["--local", "--worktree"]
        .iter()
        .flat_map(|scope| {
            Command::new(git)
                .args(["config", scope, "--list", "--name-only"])
                .current_dir(cwd)
                .env_clear()
                .envs(env)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|out| out.status.success())
                .map_or_else(Vec::new, |out| {
                    String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .map(str::to_owned)
                        .collect::<Vec<String>>()
                })
        })
        .collect()
}

fn is_workspace_name(name: &str) -> bool {
    let mut letters = name.chars();

    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && letters.all(|rest| rest.is_ascii_alphanumeric() || matches!(rest, '.' | '_' | '-'))
}

/// Everything that must still hold when a request is about to run: the workspace, a folder inside it, a program that exists and the deny list.
pub(crate) fn preflight(record: &Record, ctx: &RunCtx<'_>) -> Plan {
    if !is_workspace_name(&record.ws) {
        return deny("the workspace name is not valid");
    }
    let ws_dir = (ctx.real)(&format!("{}/{}", ctx.root, record.ws));

    if !is_dir(&ws_dir) {
        return deny(format!("workspace {} no longer exists", record.ws));
    }

    if (ctx.real)(&record.cwd) != record.cwd
        || !within(&record.cwd, &ws_dir)
        || !is_dir(&record.cwd)
    {
        return deny(format!(
            "the folder {} is not inside workspace {}",
            record.cwd, record.ws
        ));
    }
    let first = record.argv.first().map_or("", String::as_str);
    let dirs = safe_path((ctx.env)("PATH").as_deref(), ctx.root);
    let Some(program) = resolve_program(first, &dirs, ctx.real) else {
        return deny(format!("{first} is not an executable on a safe PATH"));
    };

    match judge((&record.ws, &record.cwd), &record.argv, ctx, &program) {
        Verdict::Ok => git_config_plan(record, ctx, program),
        Verdict::Deny(reason) => deny(reason),
        Verdict::Manual(reason) => Plan::Stop {
            manual: true,
            reason,
        },
    }
}

/// A git whose own repository config sets a key that runs a program is stopped for the user to look at first.
fn git_config_plan(record: &Record, ctx: &RunCtx<'_>, program: String) -> Plan {
    if Path::new(&program)
        .file_name()
        .is_none_or(|name| name != "git")
    {
        return Plan::Run { program };
    }
    let keys = (ctx.config_keys)(&program, &record.cwd, &scrubbed_env(ctx, &record.ws));

    // a pattern that did not compile counts every key as one that runs a program
    let runs = |key: &str| {
        GIT_RUNNING_KEY
            .as_ref()
            .is_none_or(|pattern| pattern.is_match(key))
    };

    keys.iter().find(|key| runs(key)).map_or_else(
        || Plan::Run { program },
        |bad| {
            deny(format!(
                "this repository's own git config sets {bad}, which runs a program: the user must look at it first"
            ))
        },
    )
}

/// How long output may still arrive after the command exits.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Bytes read past the cap, so redaction sees a secret that straddles it.
const OVERLAP_BYTES: usize = 512;

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    truncated: bool,
}

fn drain(mut stream: impl Read, shared: &Mutex<Capture>, cap: usize) {
    let mut chunk = [0_u8; 8192];

    while let Ok(count) = stream.read(&mut chunk) {
        if count == 0 {
            break;
        }
        let mut capture = shared.lock().unwrap_or_else(PoisonError::into_inner);
        let room = cap
            .saturating_add(OVERLAP_BYTES)
            .saturating_sub(capture.bytes.len());
        let take = count.min(room);

        capture
            .bytes
            .extend_from_slice(chunk.get(..take).unwrap_or_default());
        capture.truncated |= take < count;
    }
}

fn spawn_drain(
    stream: impl Read + Send + 'static,
    shared: &Arc<Mutex<Capture>>,
    done: &Sender<()>,
    cap: usize,
) {
    let (shared, done) = (Arc::clone(shared), done.clone());

    std::thread::spawn(move || {
        drain(stream, &shared, cap);
        done.send(()).unwrap_or_default();
    });
}

/// The name of a signal a request's process died of.
fn signal_name(signal: i32) -> Option<&'static str> {
    const NAMES: [&str; 15] = [
        "SIGHUP", "SIGINT", "SIGQUIT", "SIGILL", "SIGTRAP", "SIGABRT", "SIGBUS", "SIGFPE",
        "SIGKILL", "SIGUSR1", "SIGSEGV", "SIGUSR2", "SIGPIPE", "SIGALRM", "SIGTERM",
    ];

    usize::try_from(signal.saturating_sub(1))
        .ok()
        .and_then(|at| NAMES.get(at))
        .copied()
}

fn kill_group(pid: u32) {
    if let Some(group) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        rustix::process::kill_process_group(group, rustix::process::Signal::KILL)
            .unwrap_or_default();
    }
}

fn failed_to_start(err: &std::io::Error) -> Finished {
    Finished {
        exit: None,
        timed_out: false,
        truncated: false,
        output: format!("could not start: {err}"),
        ms: 0,
        signal: None,
    }
}

/// Spawn the program with no shell in its own process group; kill the group on timeout and when the command exits.
pub(crate) fn execute(input: &ExecInput) -> Finished {
    let started = Instant::now();
    let spawned = Command::new(&input.program)
        .arg0(&input.name)
        .args(&input.args)
        .current_dir(&input.cwd)
        .env_clear()
        .envs(&input.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => return failed_to_start(&err),
    };
    let shared = Arc::new(Mutex::new(Capture::default()));
    let (done, finished) = channel::<()>();
    if let Some(pipe) = child.stdout.take() {
        spawn_drain(pipe, &shared, &done, input.output_bytes);
    }

    if let Some(pipe) = child.stderr.take() {
        spawn_drain(pipe, &shared, &done, input.output_bytes);
    }
    drop(done);
    let limit = Duration::from_millis(u64::try_from(input.timeout_ms).unwrap_or_default());
    let (status, timed_out) = wait_or_kill(&mut child, started, limit);

    kill_group(child.id());
    let late = (0..2).any(|_| finished.recv_timeout(DRAIN_GRACE).is_err());
    let capture = shared.lock().unwrap_or_else(PoisonError::into_inner);

    finish(
        &capture.bytes,
        capture.truncated || late,
        (status, timed_out),
        (input.output_bytes, started.elapsed()),
    )
}

/// Wait for the child; at the limit kill its whole group and reap it. The second value says the limit was hit.
fn wait_or_kill(
    child: &mut std::process::Child,
    started: Instant,
    limit: Duration,
) -> (Option<std::process::ExitStatus>, bool) {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return (Some(status), false),
            Ok(None) if started.elapsed() < limit => {
                std::thread::park_timeout(Duration::from_millis(5));
            }
            _ => {
                kill_group(child.id());

                return (child.wait().ok(), true);
            }
        }
    }
}

/// The result: redact the whole capture, then cut, so a secret that straddles the cap does not leave as a prefix.
fn finish(
    bytes: &[u8],
    truncated: bool,
    (status, timed_out): (Option<std::process::ExitStatus>, bool),
    (cap, took): (usize, Duration),
) -> Finished {
    let redacted = redact_output(&String::from_utf8_lossy(bytes));
    let cut = redacted
        .as_bytes()
        .get(..cap)
        .unwrap_or(redacted.as_bytes());
    let signal = status.and_then(|found| found.signal());
    let code = status.and_then(|found| found.code()).map(i64::from);

    Finished {
        exit: if timed_out {
            None
        } else {
            code.or_else(|| signal.map(|number| i64::from(number).saturating_add(128)))
        },
        timed_out,
        truncated: truncated || redacted.len() > cap,
        output: String::from_utf8_lossy(cut).into_owned(),
        ms: i64::try_from(took.as_millis()).unwrap_or(i64::MAX),
        signal: signal.and_then(signal_name).map(str::to_owned),
    }
}

/// Why a request did not run, or the record after it did.
pub(crate) type Outcome = Result<Record, String>;

fn event<'a>(record: &'a Record, what: &'static str, decision: Option<Decision>) -> Event<'a> {
    Event {
        what,
        program: record.argv.first().map_or("", String::as_str),
        tainted: record.tainted,
        decision: decision.map(Decision::name),
        ran: None,
    }
}

/// The request stopped before it ran: marked refused (or manual for a sudo), audited and in history.
fn stop(
    record: &Record,
    (manual, reason): (bool, &str),
    ctx: &RunCtx<'_>,
    decision: Decision,
    now: i64,
) -> Outcome {
    let status = if manual {
        Status::Manual
    } else {
        Status::Refused
    };
    let patch = [
        ("status", json!(status.name())),
        ("refusal", json!(reason)),
        ("decidedAt", json!(now)),
    ];

    transition(ctx.meta, &record.id, &[Status::Pending], &patch, now)
        .map_err(|err| err.to_string())?;
    audit(
        ctx.meta,
        "refused",
        record,
        now,
        &[("reason", json!(reason))],
    );
    history::record(
        ctx.meta,
        &record.ws,
        now,
        &event(record, "refused", Some(decision)),
    );

    Err(reason.to_owned())
}

/// Run a pending request now under decision: judge it again, mark it running, execute, record the result.
pub(crate) fn run_now(
    record: &Record,
    decision: Decision,
    ctx: &RunCtx<'_>,
    now: &dyn Fn() -> i64,
) -> Outcome {
    let started = now();
    let program = match preflight(record, ctx) {
        Plan::Stop { manual, reason } => {
            return stop(record, (manual, &reason), ctx, decision, started);
        }
        Plan::Run { program } => program,
    };
    let patch = [
        ("status", json!(Status::Running.name())),
        ("decision", json!(decision.name())),
        ("decidedAt", json!(started)),
        ("startedAt", json!(started)),
    ];
    let Some(running) = transition(ctx.meta, &record.id, &[Status::Pending], &patch, started)
        .map_err(|err| err.to_string())?
    else {
        return Err("the request is no longer pending (decided, expired or removed)".to_owned());
    };

    audit(
        ctx.meta,
        "running",
        &running,
        started,
        &[("decision", json!(decision.name()))],
    );
    history::record(
        ctx.meta,
        &record.ws,
        started,
        &event(&running, "approved", Some(decision)),
    );
    let mut result = (ctx.exec)(&ExecInput {
        program,
        name: Path::new(record.argv.first().map_or("", String::as_str))
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        args: record.argv.iter().skip(1).cloned().collect(),
        cwd: record.cwd.clone(),
        env: scrubbed_env(ctx, &record.ws),
        timeout_ms: record.timeout_ms,
        output_bytes: ctx.output_bytes,
    });

    result.output = cut_chars(&redact_output(&result.output), ctx.output_bytes);
    settle(&running, &result, decision, ctx, now)
}

/// The first cap UTF-16 units of the text, cut at a character.
fn cut_chars(text: &str, cap: usize) -> String {
    let mut used = 0_usize;

    text.chars()
        .take_while(|letter| {
            used = used.saturating_add(letter.len_utf16());

            used <= cap
        })
        .collect()
}

/// Record how the run ended: the request file, the audit line and the history.
fn settle(
    running: &Record,
    result: &Finished,
    decision: Decision,
    ctx: &RunCtx<'_>,
    now: &dyn Fn() -> i64,
) -> Outcome {
    let ok = result.exit == Some(0);
    let status = if ok { Status::Done } else { Status::Failed };
    let patch = [
        ("status", json!(status.name())),
        ("result", result.to_json()),
    ];
    let at = now();
    let done = transition(ctx.meta, &running.id, &[Status::Running], &patch, at)
        .map_err(|err| err.to_string())?;
    let extra = [
        ("exit", json!(result.exit)),
        ("timedOut", json!(result.timed_out)),
    ];

    audit(
        ctx.meta,
        if ok { "done" } else { "failed" },
        running,
        now(),
        &extra,
    );
    history::record(
        ctx.meta,
        &running.ws,
        now(),
        &Event {
            ran: Some((result.exit, result.ms)),
            ..event(running, "ran", Some(decision))
        },
    );

    done.ok_or_else(|| "the request vanished while it ran".to_owned())
}

/// A routed permission prompt is allowed once: nothing runs here, the waiting hook reads the decision. No standing grant.
fn allow_prompt(record: &Record, scope: Decision, ctx: &RunCtx<'_>, now: i64) -> Outcome {
    if scope == Decision::Workspace {
        return Err("a permission prompt can only be allowed once".to_owned());
    }
    let patch = [
        ("status", json!(Status::Done.name())),
        ("decision", json!(Decision::Once.name())),
        ("decidedAt", json!(now)),
    ];
    let Some(done) = transition(ctx.meta, &record.id, &[Status::Pending], &patch, now)
        .map_err(|err| err.to_string())?
    else {
        return Err("the prompt is no longer pending (decided, expired or removed)".to_owned());
    };

    audit(ctx.meta, "allowed", &done, now, &[]);
    history::record(
        ctx.meta,
        &record.ws,
        now,
        &event(&done, "approved", Some(Decision::Once)),
    );

    Ok(done)
}

/// The user's approval. digest is what they were shown: if the file no longer matches it, nothing runs. A tainted request is approved once only: a
/// standing grant would let injected text repeat. Judged again here, so a changed deny list or a swapped folder cannot ride an old click.
pub(crate) fn approve(
    id: &str,
    scope: Decision,
    digest: &str,
    ctx: &RunCtx<'_>,
    now: &dyn Fn() -> i64,
) -> Outcome {
    let Some(record) = read_request(ctx.meta, id) else {
        return Err("no such request (or its file changed)".to_owned());
    };

    if record.digest != digest {
        return Err("the request changed since it was shown: look again".to_owned());
    }
    let status = record.status_at(now());

    if status != Status::Pending {
        return Err(format!("the request is {}", status.name()));
    }

    if scope == Decision::Workspace && record.tainted {
        return Err("a tainted request can only be approved once".to_owned());
    }

    if record.permission {
        return allow_prompt(&record, scope, ctx, now());
    }
    let ran = run_now(&record, scope, ctx, now)?;

    if scope == Decision::Workspace
        && let Err(err) = add_grant(
            ctx.meta,
            (&record.ws, &argv_key_of(&record.argv), &record.cwd),
            ctx.grant_ms,
            now(),
        )
    {
        // the command already ran: keep its result, and say the grant is missing
        audit(
            ctx.meta,
            "grant-failed",
            &record,
            now(),
            &[("reason", json!(err.to_string()))],
        );
    }

    Ok(ran)
}
