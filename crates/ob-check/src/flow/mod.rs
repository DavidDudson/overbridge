//! The plain `overbridge check [repo] -- <cmd>` flow, composed from this crate and `ob-checkq`.
//!
//! Anything unreadable is a refusal (`overbridge: <message>`, exit 1), decided before anything is run.

use ob_shellview::Vocabulary;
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
use ob_checkq::estimate::{
    peak_for, read_estimates, read_peaks, record_peak, record_run_time, recorded_for,
};
use ob_checkq::gate::{self, loses_heavy_skip, skips_queue};
use ob_checkq::hold::{HOLD_ENV, Stamped};
use ob_checkq::jobserver::Jobs;
use ob_checkq::pass::{
    Entry, Failure, InputsScope, Pass, ReplayScope, failed_on, failure_kind, failure_marker,
    passed_on, read_failures, read_passes, reads_a_ref, record_failure, record_success, ref_stamp,
    replay_line, replayable_failure, should_record, worktree_inputs_stamp,
};
use ob_checkq::predict::{record_sample, system_load_percent};
use ob_checkq::run::{
    Finished, Launch, Limits, kill_group, supervise, system_clock_ms, usage_report_path,
};
use ob_checkq::scope::{find_refusal, refusal_message};
use ob_provider::{EnvValue, Registry};

use crate::changed::{Planner, lint};
use ob_checkq::ticket::{Ticket, file_name};
use ob_checkq::timeout::{self, limit_for};
use ob_checkq::watch::{KILL_GRACE_ENV, kill_grace_ms, timeout_refusal};
use ob_env::Env;
use ob_proto::state_view::{self, StateError, Workspaces};
use ob_shellview::{runner_in, shell_quote};
use serde_json::Value;
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

mod agent;
pub(crate) use agent::WakeRun;
mod defer;
mod inbox_gate;
mod modes;
mod nested;
mod session;
mod settle;
mod warm;

use crate::args::shell;
use crate::args::{self, Located, Parse, Parsed, Stop, Target, js_relative};
use crate::progress_facts::{self, check_key};
use crate::queue::{self, Clock, Open, SystemClock, SystemHost, WaitConfig, wait_for_start};
use crate::record::{self, ClaimContext, Class, Ended, Run, workspace_class};
use nested::run_nested;
use ob_proto::history::{CheckRunMode, ReuseOutcome};
use ob_proto::state::Task;
use ob_shellview::redact_command;
use session::queued;
use settle::{Content, Stored, joined, record_outcome, replay, report, stored_failure};

use crate::flow_git::{GitWorktree, resolve_ref, worktree_tree};
use crate::flow_heavy::is_heavy;
use crate::flow_view::outcome_lines;
use crate::worklist_facts::{Worklist, facts_of};
use ob_ws::item_id_of;

/// How a native check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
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
        Stop::Refuse(message) => refused(log, &message),
    }
}

fn runner_refusal(command: &str, vocabulary: Vocabulary) -> Option<String> {
    runner_in(command, vocabulary).map(|runner| {
        format!("`{runner}` downloads and runs unpinned code. Use an installed tool (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user.")
    })
}

/// The job and test-thread caps of a run, except those the caller exports.
fn cargo_env(jobs: Option<u64>, vars: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let keys = [
        "CARGO_BUILD_JOBS",
        "NEXTEST_TEST_THREADS",
        "RUST_TEST_THREADS",
    ];

    jobs.map_or_else(Vec::new, |count| {
        keys.iter()
            .filter(|key| !set(vars, key))
            .map(|key| ((*key).to_owned(), count.to_string()))
            .collect()
    })
}

/// The variables of a check run: each tool capped at `threads` workers (cargo at its share of the cores) and one nx
/// cache per repo.
fn check_env(
    providers: Registry,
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
        out.extend(cargo_env(caps.cargo_jobs, vars));
        let threads = width.to_string();
        out.extend(providers.check_env().filter_map(|var| {
            let value = match var.value {
                EnvValue::Fixed(value) => value.to_owned(),
                EnvValue::Threads => threads.clone(),
                EnvValue::CacheDir(_) => return None,
            };

            Some((var.name.to_owned(), value))
        }));
        for key in ["GOMAXPROCS", "UV_THREADPOOL_SIZE"] {
            out.push((key.to_owned(), threads.clone()));
        }
        out.extend(providers.check_env().filter_map(|var| {
            let EnvValue::CacheDir(dir) = var.value else {
                return None;
            };
            if set(vars, var.name) {
                return None;
            }
            let mut cache = meta.join(dir).join(who.repo);
            if who.review {
                cache.push(who.ws);
            }

            Some((var.name.to_owned(), cache.to_string_lossy().into_owned()))
        }));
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
    cargo_jobs: Option<u64>,
    /// The cargo jobs all running checks share; 0 leaves each to its own count.
    job_budget: u64,
}

/// The share of the cores one heavy check may build and test on, when several run at once. `None` leaves cargo to
/// its own config, which these variables would override.
fn cargo_jobs(cores: u64, heavy_max_parallel: u64) -> Option<u64> {
    let share = cores.checked_div(heavy_max_parallel)?.max(1);

    (share < cores).then_some(share)
}

/// The jobs a run shares with the other checks: only for a heavy cargo run whose caller brings no
/// jobserver and no job count of its own, as cargo drops its own count for an inherited jobserver.
fn shared_jobs(
    budget: u64,
    cargo: bool,
    argv: &[String],
    meta: &Path,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Option<Jobs> {
    let inherited = ["CARGO_MAKEFLAGS", "MAKEFLAGS"]
        .iter()
        .any(|key| vars(key).is_some_and(|flags| flags.contains("--jobserver")));
    let counted = set(vars, "CARGO_BUILD_JOBS")
        || argv
            .iter()
            .any(|arg| arg.starts_with("-j") || arg.starts_with("--jobs"));
    let budget = usize::try_from(budget).ok().filter(|count| *count > 0)?;

    (cargo && !inherited && !counted).then(|| Jobs {
        dir: meta.join("jobserver"),
        budget,
    })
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
        skip_queue_seconds: cq_u64(config, "skipQueueSeconds", 10),
        load_settle_ms: checkq.queue.load_settle_ms(),
        skip_min_runs: checkq.queue.skip_min_runs(),
        heavy_skip_queue_seconds: cq_u64(config, "heavySkipQueueSeconds", 10),
        heavy_memory_floor_bytes: cq_u64(config, "heavyMemoryFloorMb", 0)
            .saturating_mul(1024 * 1024),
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
        timeout_headroom: cq_u64(config, "timeoutHeadroom", 2),
        max_timeout_seconds: cq_u64(config, "maxTimeoutSeconds", 480),
    }
}

/// The state file; none when there is no file.
fn read_state(meta: &Path) -> Result<Option<Value>, StateError> {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))
}

/// Whether the workspace is a review environment; a damaged state counts as one for a `review-` name.
/// `class_of` refuses a damaged state with the reason before the run starts.
fn is_review(meta: &Path, ws: &str) -> bool {
    let review = || -> Result<Option<bool>, StateError> {
        let Some(state) = read_state(meta)? else {
            return Ok(None);
        };
        let record = Workspaces::of(&state)?.record(ws)?;

        Ok(Some(record.is_some_and(|record| {
            record
                .fields()
                .get("review")
                .is_some_and(|mark| !mark.is_null())
        })))
    };

    review()
        .ok()
        .flatten()
        .unwrap_or_else(|| ws.starts_with("review-"))
}

/// Everything decided before the queue.
#[derive(Debug)]
struct Plan {
    vocabulary: Vocabulary,
    planners: &'static [Planner],
    target: Target,
    /// The shell-quoted command: what tickets, history and the pass store call it.
    command: String,
    inv: shell::Invocation,
    heavy: bool,
    class: Option<Class>,
    timeout_seconds: u64,
    stall_seconds: u64,
    /// `check-queue.sccache`.
    sccache: bool,
    /// Whether the command builds, so `check-split` runs one per worktree.
    compiles: bool,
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

/// The highest class of the workspace's claims. A claimed repo whose config does not load is left out, with a line in `notes`.
fn class_of(
    env: &Env,
    located: &Located,
    target: &Target,
    notes: &mut Vec<String>,
    worklist: Worklist,
) -> Result<Option<Class>, Stop> {
    let unreadable = || Stop::Refuse(args::UNREADABLE.to_owned());
    let damaged = |fault: StateError| Stop::Refuse(format!("{}: {fault}", args::UNREADABLE));
    let state = read_state(&env.meta())
        .map_err(damaged)?
        .ok_or_else(unreadable)?;
    let record = Workspaces::of(&state)
        .and_then(|all| all.record(&target.ws))
        .map_err(damaged)?
        .filter(|record| record.has("repos"))
        .ok_or_else(unreadable)?;
    let mut loaded: Vec<(String, Option<String>, Value)> = Vec::new();

    for claim in record.claims().map_err(damaged)? {
        let name = claim.repo();
        let branch = claim.branch().map_err(damaged)?.map(str::to_owned);
        let config = if name == target.repo {
            target.config.clone()
        } else {
            let other = Located {
                ws: target.ws.clone(),
                repo: name.to_owned(),
                repos: located.repos.clone(),
                cwd: env.root.join(&target.ws).join(name),
            };
            match args::load(env, &other) {
                Ok(tick) => tick.config,
                Err(Stop::Refuse(why)) => {
                    notes.push(format!(
                        "overbridge check: {name}'s config did not load, so its class is left out of {}'s: {why}",
                        target.ws
                    ));
                    continue;
                }
            }
        };
        loaded.push((name.to_owned(), branch, config));
    }
    let contexts: Vec<ClaimContext<'_>> = loaded
        .iter()
        .map(|(name, branch, config)| ClaimContext {
            config,
            branch: branch.clone(),
            item: Some(item_id_of(
                config.get("projectManagement"),
                branch.as_deref(),
            ))
            .filter(|id| !id.is_empty()),
            repo: Some(name.clone()),
        })
        .collect();
    let held = std::cell::OnceCell::new();

    Ok(workspace_class(&contexts, &|repo, item| {
        let cache = held.get_or_init(|| worklist().map(|found| found.to_string()));

        facts_of(cache.as_deref(), repo, item)
    }))
}

/// Everything from the repo's config to the class: the refusals and the settings of the run.
fn plan(
    env: &Env,
    parsed: &Parsed,
    located: &Located,
    io: Io<'_>,
    log: &mut dyn FnMut(&str),
) -> Result<Plan, Exit> {
    let Io { worklist, .. } = io;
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
    let command = quoted(&argv);

    scope_check(&target.config, &argv, &command, io, log)
        .inspect_err(|_| record_refusal(&env.meta(), &target, &command))?;
    defer_check(&env.meta(), &target, parsed, io).map_err(|why| refused(log, &why))?;

    let heavy = is_heavy(io.providers, io.planners, &argv);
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
    let class = class_of(env, located, &target, &mut notes, worklist)
        .map_err(|string| stopped(log, string))?;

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
        vocabulary: io.providers.vocabulary(),
        planners: io.planners,
        timeout_seconds: parsed.timeout_seconds.unwrap_or(limit.seconds),
        stall_seconds: cq_u64(config, "stallSeconds", 60),
        sccache: config
            .pointer("/checkQueue/sccache")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        wait_seconds: cq_u64(config, "waitSeconds", 900),
        gate: gate_settings(config, &checkq),
        caps: caps_of(config),
        compiles: io
            .planners
            .iter()
            .any(|planner| (planner.compiles)(&command)),
        command,
        inv,
        heavy,
        class,
        target,
        checkq,
    })
}

/// The worker caps of a run from the repo's config.
fn caps_of(config: &Value) -> Caps {
    let cores =
        thread::available_parallelism().map_or(1, |count| u64::try_from(count.get()).unwrap_or(1));

    Caps {
        threads: cq_u64(config, "threads", 2),
        heavy_threads: cq_u64(config, "heavyThreads", 1),
        heavy_memory_mb: cq_u64(config, "heavyMemoryMb", 4096),
        job_budget: cq_u64(config, "jobBudget", cores),
        cargo_jobs: cargo_jobs(cores, cq_u64(config, "heavyMaxParallel", 1)),
    }
}

fn quoted(argv: &[String]) -> String {
    argv.iter()
        .map(|word| shell_quote(word))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Refuse a `check-defer` command while a step of the workspace's task list is still to start.
fn defer_check(meta: &Path, target: &Target, parsed: &Parsed, io: Io<'_>) -> Result<(), String> {
    let defer = strings(target.config.pointer("/checkDefer"));
    let held = ob_checkq::hold::parse((io.vars)(HOLD_ENV).as_deref()).is_some();

    if defer.is_empty() || parsed.force || io.from_changed || held {
        return Ok(());
    }
    let state = read_state(meta)
        .map_err(|fault| format!("overbridge check refused: {fault}"))?
        .unwrap_or_default();
    let tasks: Vec<Task> = Workspaces::of(&state)
        .and_then(|all| all.record(&target.ws))
        .ok()
        .flatten()
        .and_then(|record| serde_json::from_value(record.fields().get("tasks")?.clone()).ok())
        .unwrap_or_default();

    defer::deferred(&defer, &parsed.command, &tasks).map_or(Ok(()), |task| {
        Err(format!(
            "overbridge check refused: {}\nTask {} ({}) is not started, and `check-defer` holds this command until every step is. Run targeted tests now and this once the change is complete, or pass --force.",
            quoted(&parsed.command), task.id, task.title
        ))
    })
}

/// Keep a command refused as too broad in the workspace's progress facts, so its checks list shows it.
fn record_refusal(meta: &Path, target: &Target, command: &str) {
    progress_facts::record_refusal(
        meta,
        &target.ws,
        check_key(&target.repo, &redact_command(command)),
        u64::try_from(system_clock_ms()).unwrap_or_default(),
    );
}

/// The `just` recipes `check --changed` may not fall back to: `check-scope.full-suite-recipes` under `enforce`.
pub(crate) fn enforced_full_suite(config: &Value) -> Vec<String> {
    let enforced = config
        .pointer("/checkScope/mode")
        .and_then(Value::as_str)
        .is_none_or(|mode| mode == "enforce");

    if enforced {
        strings(config.pointer("/checkScope/fullSuiteRecipes"))
    } else {
        Vec::new()
    }
}

/// The scope rule of `check-scope.mode`: refuse (`enforce`), warn and go on, or skip the check (`off`).
fn scope_check(
    config: &Value,
    argv: &[String],
    command: &str,
    io: Io<'_>,
    log: &mut dyn FnMut(&str),
) -> Result<(), Exit> {
    let Io {
        vars, from_changed, ..
    } = io;
    // a detached holder reruns a command its parent already let through
    let full_allowed = from_changed || ob_checkq::hold::parse(vars(HOLD_ENV).as_deref()).is_some();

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
    let full_suite = strings(config.pointer("/checkScope/fullSuiteRecipes"));
    let Some(refusal) = find_refusal(
        (argv, io.providers.vocabulary()),
        max,
        (!full_allowed).then_some(full_suite.as_slice()),
        &inherited,
        // `--changed` plans `nx run` only for a lint target that is not ESLint
        !(full_allowed && matches!(argv, [nx, run, ..] if nx == "nx" && run == "run"))
            && lint::changed_only(config, ob_proc::next_major()),
    ) else {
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
    inputs_scope: InputsScope,
    ref_reuse: bool,
}

impl Stamper<'_> {
    /// The inputs' stamp, else the tree (with the refs it names when the command reads any).
    fn current(&self) -> Option<String> {
        if let Some(globs) = &self.inputs {
            return worktree_inputs_stamp(
                &self.worktree.to_string_lossy(),
                globs,
                self.inputs_scope,
                &GitWorktree,
            );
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
                queue::WaitCause::Memory => record::WaitCause::Memory,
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

#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub providers: Registry,
    /// The build tools, in the order they claim a repo.
    pub planners: &'static [Planner],
    pub vars: &'a dyn Fn(&str) -> Option<String>,
    pub worklist: fn() -> Option<Value>,
}

impl std::fmt::Debug for Sources<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Sources").finish_non_exhaustive()
    }
}

/// What a run reads and writes outside its plan.
#[derive(Clone, Copy)]
pub(crate) struct Io<'a> {
    pub(crate) providers: Registry,
    pub(crate) planners: &'static [Planner],
    pub(crate) vars: &'a dyn Fn(&str) -> Option<String>,
    pub(crate) stdout_file: Option<&'a Path>,
    /// Set for a step of a `--changed` run.
    pub(crate) wake: Option<&'a WakeRun>,
    /// Set for a `--changed` step, whose command may run the full cargo or `just` suite.
    pub(crate) from_changed: bool,
    pub(crate) worklist: Worklist,
}

/// The paths and facts a run needs besides its plan.
struct Ctx<'a> {
    providers: Registry,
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

impl Ctx<'_> {
    /// A detached holder reruns a plain `check`, so its stamp carries what really asked.
    fn run_mode(&self) -> CheckRunMode {
        self.hold
            .and_then(|held| held.mode.clone())
            .and_then(|text| serde_json::from_value(Value::String(text)).ok())
            .unwrap_or_else(|| self.parsed.mode.clone())
    }
}

const fn has_view(pred: &Parsed) -> bool {
    pred.quiet || pred.tail.is_some() || pred.grep.is_some()
}

/// Run `overbridge check [repo] -- <cmd>`.
///
/// `args` are the words after `check`, `vars` reads the environment, `log` gets each line for
/// stderr (without its newline). The command's own output goes straight to this process's stdout and stderr, so `out` is not written.
pub fn run(
    env: &Env,
    args: &[String],
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
    _out: &mut dyn Write,
) -> Exit {
    if args == ["--warm"] {
        return warm::run(env, sources, log);
    }
    // a queued or running check's own steps are not new runs
    let nested = set(sources.vars, HELD_ENV) || set(sources.vars, HOLD_ENV);
    let parsed = match args::parse(args) {
        Parse::Run(pred) => *pred,
        Parse::Mode(mode) => {
            return match unacknowledged(env, &mode.at, nested) {
                Some(why) => refused(log, &why),
                None => modes::run(env, &mode, sources, log),
            };
        }
        Parse::Refuse(message) => return refused(log, &message),
    };

    if let Some(why) = unacknowledged(env, &parsed, nested) {
        return refused(log, &why);
    }
    let split = (!nested)
        .then(|| modes::split_of(env, sources.planners, &parsed))
        .flatten();

    match split {
        Some(split) => modes::split(env, &parsed, split, sources, log),
        None => run_plain(env, &parsed, None, sources, log),
    }
}

fn unacknowledged(env: &Env, at: &Parsed, nested: bool) -> Option<String> {
    let ws = at.ws.as_ref().or(env.name.as_ref()).filter(|_| !nested)?;
    inbox_gate::refusal(
        &ob_fs::inbox::read(&env.meta(), ws),
        ob_proc::next_major(),
        at.ws.as_deref(),
    )
}

fn run_plain(
    env: &Env,
    parsed: &Parsed,
    stdout_file: Option<&Path>,
    sources: Sources<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    run_with(
        env,
        parsed,
        Io {
            providers: sources.providers,
            planners: sources.planners,
            vars: sources.vars,
            stdout_file,
            wake: None,
            from_changed: false,
            worklist: sources.worklist,
        },
        log,
    )
}

pub(crate) fn run_with(env: &Env, parsed: &Parsed, io: Io<'_>, log: &mut dyn FnMut(&str)) -> Exit {
    let Io { vars, .. } = io;
    let located = match args::locate(env, parsed) {
        Ok(lhs_line) => lhs_line,
        Err(stop) => return stopped(log, stop),
    };

    if let Some(runner) = runner_refusal(&parsed.command.join(" "), io.providers.vocabulary()) {
        return refused(log, &runner);
    }
    if let Some(chained) = chain_refusal(&parsed.command, &located.repo) {
        return refused(log, &chained);
    }
    let plan = match plan(env, parsed, &located, io, log) {
        Ok(pred) => pred,
        Err(exit) => return exit,
    };

    let (Ok(code) | Err(Exit::Code(code))) = finish(env, parsed, &plan, io, log);
    agent::settle_early(&env.meta(), &plan, code, vars);

    Exit::Code(code)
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
    let inputs_scope = if strings(config.pointer("/checkVerifyOnly")).contains(command) {
        InputsScope::Repo
    } else {
        InputsScope::Worktree
    };
    let reads_ref = reads_a_ref(command);
    let ref_reuse = reads_ref && inputs.is_none() && ref_reuse_configured(config);
    let stamper = Stamper {
        worktree: &plan.target.dir,
        cwd: &plan.inv.cwd,
        command,
        inputs,
        inputs_scope,
        ref_reuse,
    };
    let stamp = run_stamp(parsed, &stamper, reads_ref, log);
    let pass_dir = js_relative(&plan.target.dir, &plan.inv.cwd);
    let scope = replay_scope(&stamper);
    let since = if parsed.fresh { i64::MAX } else { 0 };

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

    if let Some((code, outcome)) = replay(&meta, plan, &content, since, log) {
        record_reuse(&meta, &plan.target, &plan.command, outcome, plan.vocabulary);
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
    if let Some(why) = wake.refusal(plan) {
        return Err(refused(log, &why));
    }
    let ctx = Ctx {
        providers: io.providers,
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

fn record_reuse(
    meta: &Path,
    target: &Target,
    command: &str,
    outcome: ReuseOutcome,
    vocabulary: Vocabulary,
) {
    let at = system_clock_ms();
    // a reused pass covers an earlier failure on the progress bar as a run's pass does
    if outcome == ReuseOutcome::Reused {
        progress_facts::record_outcome(
            meta,
            &target.ws,
            check_key(&target.repo, &redact_command(command)),
            true,
            u64::try_from(at).unwrap_or_default(),
        );
    }
    crate::outcome_facts::reused(meta, target, command, outcome, at);
    // best effort, as a run's record: the exit code never depends on the history
    drop(record::append_reuse(
        &meta.join("history"),
        &target.ws,
        record::reuse(
            at,
            &target.repo,
            command,
            (&target.check_kinds(), vocabulary),
            outcome,
        ),
    ));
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
