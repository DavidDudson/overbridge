//! The plain `overbridge check [repo] -- <cmd>` flow.
//!
//! It is `checkOnce` of `src/commands.ts` and `runCheck` of `src/check-queue.ts`,
//! composed from the pieces of this crate and `ob-checkq`. Output text is the TypeScript text.
//!
//! What native code does not judge is [`Exit::Fallback`], decided before anything is printed or run: the caller then runs the
//! TypeScript CLI with the same arguments. Those are every flag `args::parse` leaves to TypeScript, and a repo whose priority rules need a work item's facts.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{IsTerminal as _, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use ob_checkq::command::{chain_refusal, path_exists, with_local_bin};
use ob_checkq::config::CheckqSection;
use ob_checkq::estimate::{read_estimates, record_run_time, recorded_for};
use ob_checkq::gate::{self, skips_queue};
use ob_checkq::hold::Stamped;
use ob_checkq::pass::{
    Entry, Failure, Pass, ReplayScope, failed_on, failure_kind, failure_marker, passed_on,
    read_failures, read_passes, reads_a_ref, record_failure, record_success, ref_stamp,
    replay_line, replayable_failure, should_record, worktree_inputs_stamp,
};
use ob_checkq::run::{Finished, Launch, Limits, kill_group, supervise, system_clock_ms};
use ob_checkq::scope::{find_refusal, refusal_message};
use ob_checkq::ticket::{Ticket, file_name};
use ob_checkq::timeout::{self, limit_for};
use ob_checkq::watch::{KILL_GRACE_ENV, kill_grace_ms, timeout_refusal};
use ob_cli::Env;
use ob_shellview::{runner_in, shell_quote};
use serde_json::Value;
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

mod agent;
pub(crate) use agent::WakeRun;
mod modes;
mod nested;
mod session;

use crate::args::shell;
use crate::args::{self, Located, Parse, Parsed, Stop, Target, js_relative};
use crate::queue::{self, Clock, Open, SystemClock, SystemHost, WaitConfig, wait_for_start};
use crate::record::{self, ClaimContext, Class, Ended, Run, workspace_class};
use ob_shellview::redact_command;
use nested::run_nested;
use session::queued;

use crate::flow_git::{GitWorktree, resolve_ref, worktree_tree};
use crate::flow_heavy::is_heavy;
use crate::flow_view::outcome_lines;

/// How a native check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Nothing was printed or run: the caller runs the TypeScript CLI with the same arguments.
    Fallback,
    /// The process exit code.
    Code(i32),
}

/// Set in a run's environment: a nested `overbridge check` then runs at once.
const HELD_ENV: &str = "OVERBRIDGE_CHECK_HELD";
/// Set to capture a run's output as if stdout and stderr were pipes. The tests set it: a nix build
/// runs its builder on a pty, which would otherwise switch capture, and the failure replay, off.
const CAPTURE_ENV: &str = "OVERBRIDGE_CHECK_CAPTURE";
/// The exit code of a check that never got its turn.
const GAVE_UP: i32 = 75;
/// How often the wait looks for a stop signal while it sleeps.
const SLICE_MS: u64 = 20;
fn set(vars: &dyn Fn(&str) -> Option<String>, key: &str) -> bool {
    vars(key).is_some_and(|val| !val.is_empty())
}

fn refused(log: &mut dyn FnMut(&str), message: &str) -> Exit {
    log(&format!("overbridge: {message}"));

    Exit::Code(1)
}

fn stopped(log: &mut dyn FnMut(&str), stop: Stop) -> Exit {
    match stop {
        Stop::Fallback => Exit::Fallback,
        Stop::Refuse(message) => refused(log, &message),
    }
}

/// `runnerRefusal` of `src/runner-ban.ts`.
fn runner_refusal(command: &str) -> Option<String> {
    runner_in(command).map(|runner| {
        format!("`{runner}` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user.")
    })
}

/// The variables of `checkEnv` in `src/check-queue.ts`: each tool capped at `threads` workers and one nx cache per repo.
fn check_env(
    caps: &Caps,
    who: &Who<'_>,
    meta: &Path,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let node = vars("NODE_OPTIONS").unwrap_or_default();
    let memory = who.heavy && caps.heavy_memory_mb > 0 && !node.contains("--max-old-space-size");
    let node_options = memory.then(|| {
        let joined = [
            node.as_str(),
            &format!("--max-old-space-size={}", caps.heavy_memory_mb),
        ]
        .iter()
        .filter(|string| !string.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");

        ("NODE_OPTIONS".to_owned(), joined)
    });
    let width = if who.heavy && caps.heavy_threads > 0 {
        caps.heavy_threads
    } else {
        caps.threads
    };
    let mut out: Vec<(String, String)> = Vec::new();

    if width > 0 {
        let threads = width.to_string();
        out.push(("NX_DAEMON".to_owned(), "false".to_owned()));
        for key in [
            "NX_PARALLEL",
            "NG_BUILD_MAX_WORKERS",
            "GOMAXPROCS",
            "UV_THREADPOOL_SIZE",
            "VITEST_MAX_WORKERS",
        ] {
            out.push((key.to_owned(), threads.clone()));
        }
        if !set(vars, "NX_CACHE_DIRECTORY") {
            let mut cache = meta.join("nx-cache").join(who.repo);
            if who.review {
                cache.push(who.ws);
            }
            out.push((
                "NX_CACHE_DIRECTORY".to_owned(),
                cache.to_string_lossy().into_owned(),
            ));
        }
    }
    out.extend(node_options);

    out
}

/// The worker caps of a run (`threads`, `heavy-threads`, `heavy-memory-mb`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Caps {
    threads: u64,
    heavy_threads: u64,
    heavy_memory_mb: u64,
}

/// Who a run is for.
#[derive(Debug, Clone, Copy)]
struct Who<'a> {
    ws: &'a str,
    repo: &'a str,
    review: bool,
    heavy: bool,
}

fn cq_u64(config: &Value, key: &str, default: u64) -> u64 {
    config
        .pointer(&format!("/checkQueue/{key}"))
        .and_then(Value::as_u64)
        .unwrap_or(default)
}

fn cq_f64(config: &Value, key: &str, default: f64) -> f64 {
    config
        .pointer(&format!("/checkQueue/{key}"))
        .and_then(Value::as_f64)
        .unwrap_or(default)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn gate_settings(config: &Value, checkq: &CheckqSection) -> gate::Settings {
    gate::Settings {
        max_load_percent: cq_f64(config, "maxLoadPercent", 300.0),
        max_cpu_percent: cq_f64(config, "maxCpuPercent", 75.0),
        max_parallel: config
            .pointer("/checkQueue/maxParallel")
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok()),
        heavy_max_parallel: usize::try_from(cq_u64(config, "heavyMaxParallel", 1)).unwrap_or(1),
        skip_queue_seconds: cq_f64(config, "skipQueueSeconds", 10.0),
        load_settle_ms: checkq.queue.load_settle_ms(),
        skip_min_runs: checkq.queue.skip_min_runs(),
    }
}

fn timeout_settings(config: &Value) -> timeout::Settings {
    let rules: Vec<timeout::Rule> = config
        .pointer("/checkQueue/timeoutRules")
        .and_then(|val| serde_json::from_value(val.clone()).ok())
        .unwrap_or_default();

    timeout::Settings {
        timeout_seconds: cq_u64(config, "timeoutSeconds", 120),
        heavy_timeout_seconds: cq_u64(config, "heavyTimeoutSeconds", 360),
        timeout_rules: rules,
        timeout_headroom: cq_f64(config, "timeoutHeadroom", 2.0),
        max_timeout_seconds: cq_u64(config, "maxTimeoutSeconds", 480),
    }
}

/// The state file, as a JSON value.
fn read_state(meta: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).ok()?).ok()
}

/// `tryReview`: whether the workspace is a review environment; an unreadable state counts as one for a `review-` name.
fn is_review(meta: &Path, ws: &str) -> bool {
    read_state(meta).map_or_else(
        || ws.starts_with("review-"),
        |string| {
            string
                .pointer(&format!("/workspaces/{}/review", pointer_key(ws)))
                .is_some_and(|res| !res.is_null())
        },
    )
}

fn pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Everything decided before the queue.
#[derive(Debug)]
struct Plan {
    target: Target,
    /// The shell-quoted command: what tickets, history and the pass store call it.
    command: String,
    inv: shell::Invocation,
    heavy: bool,
    class: Option<Class>,
    timeout_seconds: u64,
    stall_seconds: u64,
    wait_seconds: u64,
    gate: gate::Settings,
    caps: Caps,
    /// The `checkq:` section: cache, output and history limits.
    checkq: CheckqSection,
}

struct Warnings(RefCell<Vec<String>>);

/// The system shell lookups, with its warnings kept for the caller to print.
struct Deps<'a> {
    inner: shell::System,
    warnings: &'a Warnings,
}

const fn ignore(_: &str) {}

/// Drop a result that only says the other side is gone.
fn swallow<Item, ErrorKind>(_: Result<Item, ErrorKind>) {}

impl shell::Deps for Deps<'_> {
    fn capture(&self, command: &str, dir: &Path) -> Result<String, args::CaptureError> {
        self.inner.capture(command, dir)
    }

    fn read(&self, file: &Path) -> Option<String> {
        self.inner.read(file)
    }

    fn store(&self, file: &Path, text: &str) -> std::io::Result<()> {
        self.inner.store(file, text)
    }

    fn cache_dir(&self) -> PathBuf {
        self.inner.cache_dir()
    }

    fn base(&self) -> HashMap<String, String> {
        self.inner.base()
    }

    fn has(&self, command: &str) -> bool {
        self.inner.has(command)
    }

    fn warn(&self, msg: &str) {
        self.warnings.0.borrow_mut().push(msg.to_owned());
    }
}

/// A repo's rules that need a work item's facts (its id, type or labels) are TypeScript's to judge.
fn needs_item_facts(config: &Value) -> bool {
    config
        .pointer("/checkQueue/priorityRules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|res| {
            ["item", "type", "label"]
                .iter()
                .any(|kind| res.get(kind).is_some_and(|val| !val.is_null()))
        })
}

/// `workspaceClass(claimContexts(...))`: the highest class of the workspace's claims. A claimed repo whose config does not load is
/// left out, with a line in `notes`.
fn class_of(
    env: &Env,
    located: &Located,
    target: &Target,
    notes: &mut Vec<String>,
) -> Result<Option<Class>, Stop> {
    let state = read_state(&env.meta()).ok_or(Stop::Fallback)?;
    let claims = state
        .pointer(&format!("/workspaces/{}/repos", pointer_key(&target.ws)))
        .and_then(Value::as_object)
        .ok_or(Stop::Fallback)?;
    let mut loaded: Vec<(String, Option<String>, Value)> = Vec::new();

    for (name, claim) in claims {
        let branch = claim
            .get("branch")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let config = if *name == target.repo {
            target.config.clone()
        } else {
            let other = Located {
                ws: target.ws.clone(),
                repo: name.clone(),
                repos: located.repos.clone(),
                cwd: env.root.join(&target.ws).join(name),
            };
            match args::load(env, &other) {
                Ok(tick) => tick.config,
                Err(Stop::Fallback) => return Err(Stop::Fallback),
                Err(Stop::Refuse(why)) => {
                    notes.push(format!(
                        "overbridge check: {name}'s config did not load, so its class is left out of {}'s: {why}",
                        target.ws
                    ));
                    continue;
                }
            }
        };
        if needs_item_facts(&config) {
            return Err(Stop::Fallback);
        }
        loaded.push((name.clone(), branch, config));
    }
    let contexts: Vec<ClaimContext<'_>> = loaded
        .iter()
        .map(|(name, branch, config)| ClaimContext {
            config,
            branch: branch.clone(),
            item: None,
            repo: Some(name.clone()),
        })
        .collect();

    Ok(workspace_class(&contexts, &|_, _| None))
}

/// Everything from the repo's config to the class: the refusals and the settings of the run.
fn plan(
    env: &Env,
    parsed: &Parsed,
    located: &Located,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> Result<Plan, Exit> {
    let argv = parsed.command.clone();
    let target = args::load(env, located).map_err(|string| stopped(log, string))?;
    let dir = target.dir.to_string_lossy().into_owned();
    let cwd = target.cwd.to_string_lossy().into_owned();
    let bin_dirs = strings(target.config.pointer("/checkQueue/binDirs"));
    let local = with_local_bin(&argv, &cwd, &dir, &bin_dirs, &path_exists);
    let warnings = Warnings(RefCell::new(Vec::new()));
    let deps = Deps {
        inner: shell::System { warn: ignore },
        warnings: &warnings,
    };
    let inv = shell::invocation(
        &target.repo,
        &target.dir,
        target.shell_spec().as_ref(),
        shell::Invocation {
            cmd: local,
            cwd: target.cwd.clone(),
            env: Vec::new(),
            stdout: None,
        },
        &deps,
    );
    for line in warnings.0.take() {
        log(&line);
    }
    let inv = inv.map_err(|string| stopped(log, string))?;
    let command = argv
        .iter()
        .map(|lhs| shell_quote(lhs))
        .collect::<Vec<_>>()
        .join(" ");

    scope_check(&target.config, &argv, &command, vars, log)?;

    let heavy = is_heavy(&argv);
    let meta = env.meta();
    let estimate = recorded_for(
        &read_estimates(&meta),
        &target.repo,
        &redact_command(&command),
    );
    let limit = limit_for(
        &timeout_settings(&target.config),
        &command,
        heavy,
        estimate.map(|err| err.run_ms),
    );

    if let Some(too_long) = timeout_refusal(parsed.timeout_seconds, limit.seconds) {
        return Err(refused(log, &too_long));
    }
    let mut notes = Vec::new();
    let class =
        class_of(env, located, &target, &mut notes).map_err(|string| stopped(log, string))?;

    if parsed.timeout_seconds.is_none() && limit.source != timeout::Source::Default {
        log(&format!(
            "overbridge check: time limit {}s ({}): {command}",
            limit.seconds,
            limit.source.as_str()
        ));
    }
    for note in &notes {
        log(note);
    }
    let config = &target.config;
    let checkq = CheckqSection::from_config(config)
        .map_err(|err| refused(log, &format!("config: {err}")))?;

    Ok(Plan {
        timeout_seconds: parsed.timeout_seconds.unwrap_or(limit.seconds),
        stall_seconds: cq_u64(config, "stallSeconds", 60),
        wait_seconds: cq_u64(config, "waitSeconds", 900),
        gate: gate_settings(config, &checkq),
        caps: Caps {
            threads: cq_u64(config, "threads", 2),
            heavy_threads: cq_u64(config, "heavyThreads", 1),
            heavy_memory_mb: cq_u64(config, "heavyMemoryMb", 4096),
        },
        command,
        inv,
        heavy,
        class,
        target,
        checkq,
    })
}

/// The scope rule of `check-scope.mode`: refuse (`enforce`), warn and go on, or skip the check (`off`).
fn scope_check(
    config: &Value,
    argv: &[String],
    command: &str,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> Result<(), Exit> {
    let mode = config
        .pointer("/checkScope/mode")
        .and_then(Value::as_str)
        .unwrap_or("enforce");

    if mode == "off" {
        return Ok(());
    }
    let max = config
        .pointer("/checkScope/maxProjects")
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(5);
    let inherited: HashMap<String, String> = vars("NX_SKIP_NX_CACHE")
        .map(|val| ("NX_SKIP_NX_CACHE".to_owned(), val))
        .into_iter()
        .collect();
    let Some(refusal) = find_refusal(argv, max, &inherited) else {
        return Ok(());
    };

    if mode == "enforce" {
        return Err(refused(
            log,
            &refusal_message(&format!("overbridge check refused: {command}"), &refusal),
        ));
    }
    log(&refusal_message(
        &format!(
            "overbridge check: unscoped, running it anyway (check-scope.mode: warn): {command}"
        ),
        &refusal,
    ));

    Ok(())
}

/// What a check's reuse is stamped with.
struct Stamper<'a> {
    worktree: &'a Path,
    cwd: &'a Path,
    command: &'a str,
    /// The command's `check-inputs` globs.
    inputs: Option<Vec<String>>,
    ref_reuse: bool,
}

impl Stamper<'_> {
    /// `currentStamp`: the inputs' stamp, else the tree (with the refs it names when the command reads any).
    fn current(&self) -> Option<String> {
        if let Some(globs) = &self.inputs {
            return worktree_inputs_stamp(&self.worktree.to_string_lossy(), globs, &GitWorktree);
        }
        let tree = worktree_tree(self.worktree)?;

        if self.ref_reuse {
            return ref_stamp(&tree, self.command, &|res| resolve_ref(self.cwd, res));
        }

        Some(tree)
    }
}

/// The wait for a turn sees time stop when a signal arrives, so it ends at once.
struct StopClock<'a> {
    stop: &'a Shared,
}

impl Clock for StopClock<'_> {
    fn now_ms(&self) -> i64 {
        if self.stop.signo.load(Ordering::SeqCst) == 0 {
            SystemClock.now_ms()
        } else {
            i64::MAX / 2
        }
    }

    fn sleep_ms(&self, ms: u64) {
        let mut left = ms;

        while left > 0 && self.stop.signo.load(Ordering::SeqCst) == 0 {
            let slice = left.min(SLICE_MS);
            SystemClock.sleep_ms(slice);
            left = left.saturating_sub(slice);
        }
    }
}

/// What the signal thread and the run share.
#[derive(Debug, Default)]
struct Shared {
    /// The first stop signal that arrived, or 0.
    signo: AtomicI32,
    /// The run's group leader, or 0 before it started.
    run_pid: AtomicI64,
}

/// A thread that kills the run's group when SIGINT, SIGTERM or SIGHUP arrives.
struct Watcher {
    shared: Arc<Shared>,
    shutdown: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

fn signal_thread(
    shared: &Shared,
    grace_ms: u64,
    ready: &mpsc::Sender<()>,
    mut stop: oneshot::Receiver<()>,
) {
    let Ok(rt) = Builder::new_current_thread().enable_all().build() else {
        swallow(ready.send(()));
        return;
    };
    rt.block_on(async {
        let (Ok(mut int), Ok(mut term), Ok(mut hup)) = (
            signal(SignalKind::interrupt()),
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) else {
            swallow(ready.send(()));
            return;
        };
        swallow(ready.send(()));
        let signo = tokio::select! {
            _ = int.recv() => 2,
            _ = term.recv() => 15,
            _ = hup.recv() => 1,
            _ = &mut stop => return,
        };
        shared.signo.store(signo, Ordering::SeqCst);
        let pid = shared.run_pid.load(Ordering::SeqCst);

        if pid > 0 {
            kill_group(pid, grace_ms);
        }
    });
}

impl Watcher {
    /// Start listening; returns once the handlers are installed.
    fn start(grace_ms: u64) -> Self {
        let shared = Arc::new(Shared::default());
        let (shutdown, stop) = oneshot::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let mine = Arc::clone(&shared);
        let handle = thread::spawn(move || signal_thread(&mine, grace_ms, &ready_tx, stop));
        swallow(ready_rx.recv());

        Self {
            shared,
            shutdown: Some(shutdown),
            handle: Some(handle),
        }
    }

    fn signo(&self) -> i32 {
        self.shared.signo.load(Ordering::SeqCst)
    }

    fn finish(mut self) {
        if let Some(tx) = self.shutdown.take() {
            swallow(tx.send(()));
        }
        if let Some(handle) = self.handle.take() {
            drop(handle.join());
        }
    }
}

impl std::fmt::Debug for Watcher {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Watcher").finish_non_exhaustive()
    }
}

/// The wait split in `record`'s unsigned form.
fn record_waits(waits: &queue::WaitsMs) -> record::WaitsMs {
    waits
        .iter()
        .filter_map(|(cause, ms)| {
            let cause = match cause {
                queue::WaitCause::Queue => record::WaitCause::Queue,
                queue::WaitCause::HeadOfLine => record::WaitCause::HeadOfLine,
                queue::WaitCause::Parallel => record::WaitCause::Parallel,
                queue::WaitCause::Heavy => record::WaitCause::Heavy,
                queue::WaitCause::Load => record::WaitCause::Load,
                queue::WaitCause::Cpu => record::WaitCause::Cpu,
                queue::WaitCause::Overhead => record::WaitCause::Overhead,
                queue::WaitCause::Detached => record::WaitCause::Detached,
            };

            Some((cause, u64::try_from(*ms).ok().filter(|map_m| *map_m > 0)?))
        })
        .collect()
}

fn exit_code_of(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|string| 128_i32.saturating_add(string)))
        .unwrap_or(1)
}

/// What a finished run left for the caller.
#[derive(Debug)]
struct Outcome {
    code: i32,
    /// The tail a failure replays.
    tail: String,
    /// The whole output, when a view asked for it.
    output: String,
}

/// What a run reads and writes outside its plan.
#[derive(Clone, Copy)]
pub(crate) struct Io<'a> {
    pub(crate) vars: &'a dyn Fn(&str) -> Option<String>,
    pub(crate) stdout_file: Option<&'a Path>,
    /// Set for a step of a `--changed` run.
    pub(crate) wake: Option<&'a WakeRun>,
}

/// The paths and facts a run needs besides its plan.
struct Ctx<'a> {
    meta: &'a Path,
    plan: &'a Plan,
    vars: &'a dyn Fn(&str) -> Option<String>,
    parsed: &'a Parsed,
    /// Whether the run's output is read for the tail a failure replays.
    reuse: bool,
    /// Where the command's stdout goes instead of ours.
    stdout_file: Option<&'a Path>,
    /// Set in a detached holder: the stamp it waits for and when it was queued.
    hold: Option<&'a Stamped>,
    /// How long the wait for the turn lasts: an agent's is shorter.
    wait_seconds: u64,
    /// The stamp of the worktree now.
    current: &'a dyn Fn() -> Option<String>,
}

const fn has_view(pred: &Parsed) -> bool {
    pred.quiet || pred.tail.is_some() || pred.grep.is_some()
}

/// `ms` as an `f64`, exact below 2^53, which no millisecond timestamp or span reaches.
fn ms_f64(ms: i64) -> f64 {
    let fallback = if ms < 0 { i32::MIN } else { i32::MAX };
    let high = i32::try_from(ms >> 32).unwrap_or(fallback);
    let low = u32::try_from(ms & 0xFFFF_FFFF).unwrap_or(0);

    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// What a check ran on: the tree or inputs stamp (none when it cannot be stamped), where it ran, and which of the two.
#[derive(Debug, Clone, Copy)]
struct Content<'a> {
    stamp: Option<&'a str>,
    pass_dir: &'a str,
    scope: ReplayScope,
}

/// Where a run's pass and failure records live: the meta folder, the plan, and the repo-relative folder it ran from.
#[derive(Clone, Copy)]
struct Stored<'a> {
    meta: &'a Path,
    plan: &'a Plan,
    pass_dir: &'a str,
}

/// `replay` of `checkOnce`: the exit code of a check that already passed, or failed, on exactly this content.
fn replay(
    meta: &Path,
    plan: &Plan,
    content: &Content<'_>,
    failures_since_ms: f64,
    log: &mut dyn FnMut(&str),
) -> Option<i32> {
    let (repo, command) = (&plan.target.repo, &plan.command);
    let Content {
        stamp,
        pass_dir,
        scope,
    } = *content;
    let stamp = stamp?;

    if passed_on(&read_passes(meta), repo, command, stamp, pass_dir) {
        log(&format!(
            "overbridge check: already passed on {}, not running it again (--force runs it anyway): {command}",
            scope.text()
        ));

        return Some(0);
    }
    let now = ms_f64(system_clock_ms());
    let failures = read_failures(meta);
    let cached = failed_on(
        &failures,
        Entry {
            repo,
            command,
            dir: pass_dir,
        },
        &Pass {
            tree: stamp.to_owned(),
            at_ms: now,
        },
        &plan.checkq.cache,
    )?;

    if cached.at_ms < failures_since_ms {
        return None;
    }
    log(&replay_line(
        cached.exit,
        now - cached.at_ms,
        scope,
        command,
    ));

    if !cached.tail.is_empty() {
        log(&format!(
            "--- last output of that run ---\n{}\n---",
            cached.tail
        ));
    }
    log(&failure_marker(failure_kind(cached.exit, command), true));

    Some(i32::try_from(cached.exit).unwrap_or(1))
}

/// Record what a finished run says about its stamp: a pass, a failure to replay, or that an older failure no longer stands.
fn record_outcome(stored: &Stored<'_>, stamp: &str, after: Option<&str>, out: &Outcome) {
    let Stored {
        meta,
        plan,
        pass_dir,
    } = *stored;
    let (repo, command) = (&plan.target.repo, &plan.command);
    let cache = &plan.checkq.cache;
    let entry = Entry {
        repo,
        command,
        dir: pass_dir,
    };
    let code = i64::from(out.code);
    let now = ms_f64(system_clock_ms());

    if should_record(code, Some(stamp), after) {
        let pass = Pass {
            tree: stamp.to_owned(),
            at_ms: now,
        };
        record_success(meta, entry, pass, cache);
        record_failure(meta, entry, None, cache);
    } else if after == Some(stamp) && replayable_failure(code, &out.tail, cache) {
        let failure = Failure {
            tree: stamp.to_owned(),
            at_ms: now,
            exit: code,
            tail: out.tail.clone(),
        };
        record_failure(meta, entry, Some(failure), cache);
    } else if after == Some(stamp) && code > 0 && code < i64::from(GAVE_UP) {
        // the command ran to an end that cannot be replayed: an older failure on this tree no longer stands
        record_failure(meta, entry, None, cache);
    }
}

/// Run `overbridge check [repo] -- <cmd>`.
///
/// `args` are the words after `check`, `vars` reads the environment, `log` gets each line
/// for stderr (without its newline). The command's own output goes straight to this process's stdout and stderr, so `out` is not written.
pub fn run(
    env: &Env,
    args: &[String],
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
    _out: &mut dyn Write,
) -> Exit {
    let parsed = match args::parse(args) {
        Parse::Run(pred) => *pred,
        Parse::Mode(mode) => return modes::run(env, &mode, vars, log),
        Parse::Fallback => return Exit::Fallback,
        Parse::Refuse(message) => return refused(log, &message),
    };

    run_plain(env, &parsed, None, vars, log)
}

fn run_plain(
    env: &Env,
    parsed: &Parsed,
    stdout_file: Option<&Path>,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    run_with(
        env,
        parsed,
        Io {
            vars,
            stdout_file,
            wake: None,
        },
        log,
    )
}

/// One plain check with its io: its stdout to a file when given, and the wake of the `--changed` run it is a step of.
pub(crate) fn run_with(env: &Env, parsed: &Parsed, io: Io<'_>, log: &mut dyn FnMut(&str)) -> Exit {
    let Io { vars, .. } = io;
    let located = match args::locate(env, parsed) {
        Ok(lhs_line) => lhs_line,
        Err(stop) => return stopped(log, stop),
    };

    if let Some(runner) = runner_refusal(&parsed.command.join(" ")) {
        return refused(log, &runner);
    }
    if let Some(chained) = chain_refusal(&parsed.command, &located.repo) {
        return refused(log, &chained);
    }
    let plan = match plan(env, parsed, &located, vars, log) {
        Ok(pred) => pred,
        Err(exit) => return exit,
    };

    match finish(env, parsed, &plan, io, log) {
        Ok(code) | Err(Exit::Code(code)) => Exit::Code(code),
        Err(Exit::Fallback) => Exit::Fallback,
    }
}

/// From the stamps to the last line: reuse, the run, the records and the printed output.
fn finish(
    env: &Env,
    parsed: &Parsed,
    plan: &Plan,
    io: Io<'_>,
    log: &mut dyn FnMut(&str),
) -> Result<i32, Exit> {
    let Io {
        vars, stdout_file, ..
    } = io;
    let meta = env.meta();
    let config = &plan.target.config;
    let command = &plan.command;
    let inputs = config
        .get("checkInputs")
        .and_then(|idx| idx.get(command.as_str()))
        .map(|guard| strings(Some(guard)));
    let reads_ref = reads_a_ref(command);
    let ref_reuse = reads_ref && inputs.is_none() && ref_reuse_configured(config);
    let stamper = Stamper {
        worktree: &plan.target.dir,
        cwd: &plan.inv.cwd,
        command,
        inputs,
        ref_reuse,
    };
    let stamp = run_stamp(parsed, &stamper, reads_ref, log);
    let pass_dir = js_relative(&plan.target.dir, &plan.inv.cwd);
    let scope = replay_scope(&stamper);
    let since = if parsed.fresh { f64::INFINITY } else { 0.0 };

    let stored = Stored {
        meta: &meta,
        plan,
        pass_dir: &pass_dir,
    };
    let content = Content {
        stamp: stamp.as_deref(),
        pass_dir: &pass_dir,
        scope,
    };

    if let Some(code) = replay(&meta, plan, &content, since, log) {
        return Ok(code);
    }
    let reuse = stamp.is_some() && output_is_piped(vars);
    let current = || stamper.current();
    let wake = agent::plan_of(env, io, stamp.as_deref(), &current);

    let site = agent::Site {
        meta: &meta,
        plan,
        pass_dir: &pass_dir,
    };

    if let Some(code) = joined(site, &wake, &content, log) {
        return Ok(code);
    }
    let ctx = Ctx {
        meta: &meta,
        plan,
        vars,
        parsed,
        reuse,
        stdout_file,
        hold: wake.hold.as_ref(),
        wait_seconds: wake.wait_seconds(plan),
        current: &current,
    };
    let started = system_clock_ms();
    let outcome = if set(vars, HELD_ENV) {
        run_nested(plan, stdout_file).map_err(|err| refused(log, &err.to_string()))?
    } else {
        queued(&ctx, log)?
    };
    let code = outcome.code;
    let cause = agent::Detach {
        parsed,
        started_ms: started,
        to_file: stdout_file.is_some(),
    };

    if code == GAVE_UP && agent::detach(site, &wake, &cause, vars, log) {
        return Ok(code);
    }
    let after = stamp.as_deref().and_then(|_| stamper.current());

    if let Some(st) = stamp.as_deref() {
        record_outcome(&stored, st, after.as_deref(), &outcome);
    }

    if let Some(hold) = &wake.hold {
        let failure = stamp
            .as_deref()
            .filter(|_| code != 0 && outcome.tail.is_empty())
            .and_then(|st| stored_failure(&stored, st));

        agent::settle_run(site, hold, code, &outcome.tail, failure);
    }
    report((parsed, plan), &outcome, started, log);

    Ok(code)
}

/// What a finished run prints: the view of its output, then the marker of a failure.
fn report(
    (parsed, plan): (&Parsed, &Plan),
    outcome: &Outcome,
    started: i64,
    log: &mut dyn FnMut(&str),
) {
    let code = outcome.code;
    let command = &plan.command;

    if has_view(parsed) {
        let elapsed_ms = system_clock_ms().saturating_sub(started);

        for line in outcome_lines(parsed, &outcome.output, code, elapsed_ms, command) {
            log(&line);
        }
    }
    if code != 0 {
        log(&failure_marker(
            failure_kind(i64::from(code), command),
            false,
        ));
    }
}

/// The exit code of a detached run of this check that this call joined or woke on, when there is one.
fn joined(
    site: agent::Site<'_>,
    wake: &agent::Agent<'_>,
    content: &Content<'_>,
    log: &mut dyn FnMut(&str),
) -> Option<i32> {
    match agent::before_queueing(site, wake, log) {
        agent::Joined::Queue => None,
        agent::Joined::Done(code) => Some(code),
        agent::Joined::Replay { since_ms } => {
            replay(site.meta, site.plan, content, ms_f64(since_ms), log)
                .or_else(|| agent::joined_without_result(wake, site.plan, log))
        }
    }
}

/// The tail of the failure stored for this stamp, which a holder reports when its output kept none.
fn stored_failure(stored: &Stored<'_>, stamp: &str) -> Option<String> {
    let entry = Entry {
        repo: &stored.plan.target.repo,
        command: &stored.plan.command,
        dir: stored.pass_dir,
    };
    let pass = Pass {
        tree: stamp.to_owned(),
        at_ms: ms_f64(system_clock_ms()),
    };

    failed_on(
        &read_failures(stored.meta),
        entry,
        &pass,
        &stored.plan.checkq.cache,
    )
    .map(|found| found.tail.clone())
}

/// Whether the config lets a check that reads refs reuse a pass (on unless configured off).
fn ref_reuse_configured(config: &Value) -> bool {
    config
        .pointer("/checkQueue/reuseRefChecks")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// The stamp to reuse a pass by, or `None` when this run may not reuse one.
fn run_stamp(
    parsed: &Parsed,
    stamper: &Stamper<'_>,
    reads_ref: bool,
    log: &mut dyn FnMut(&str),
) -> Option<String> {
    let stamp = if parsed.force || (reads_ref && !stamper.ref_reuse) {
        None
    } else {
        stamper.current()
    };

    if stamper.inputs.is_some() && !parsed.force && stamp.is_none() && !reads_ref {
        log(&format!(
            "overbridge check: check-inputs for this command matched no readable file (or git ls-files failed), so it runs without reuse: {}",
            stamper.command
        ));
    }

    stamp
}

const fn replay_scope(stamper: &Stamper<'_>) -> ReplayScope {
    if stamper.inputs.is_some() {
        ReplayScope::Inputs
    } else {
        ReplayScope::Tree
    }
}

/// Whether the output is captured by a caller or neither stream is a terminal.
fn output_is_piped(vars: &dyn Fn(&str) -> Option<String>) -> bool {
    set(vars, CAPTURE_ENV) || (!std::io::stdout().is_terminal() && !std::io::stderr().is_terminal())
}

#[cfg(test)]
mod tests;
