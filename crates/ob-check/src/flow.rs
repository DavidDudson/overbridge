//! The plain `overbridge check [repo] -- <cmd>` flow: `checkOnce` of `src/commands.ts` and `runCheck` of `src/check-queue.ts`,
//! composed from the pieces of this crate and `ob-checkq`. Output text is the TypeScript text.
//!
//! What native code does not judge is [`Exit::Fallback`], decided before anything is printed or run: the caller then runs the
//! TypeScript CLI with the same arguments. Those are the agent wake and holder logic (`CLAUDECODE`, `OVERBRIDGE_CHECK_HOLD`),
//! every flag `args::parse` leaves to TypeScript, and a repo whose priority rules need a work item's facts.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ob_checkq::command::{chain_refusal, path_exists, with_local_bin};
use ob_checkq::estimate::{estimate_for, read_estimates, record_run_time};
use ob_checkq::gate::{GateSettings, skips_queue};
use ob_checkq::pass::{
    Failure, ReplayScope, Worktree, failed_on, failure_kind, failure_marker, passed_on,
    read_failures, read_passes, reads_a_ref, record_failure, record_pass, ref_stamp, replay_line,
    replayable_failure, should_record, worktree_inputs_stamp,
};
use ob_checkq::run::{Limits, RunResult, RunSpec, kill_group, run_held, system_clock_ms};
use ob_checkq::scope::{refusal_message, scope_refusal};
use ob_checkq::ticket::{Ticket, ticket_name};
use ob_checkq::timeout::{TimeoutRule, TimeoutSettings, TimeoutSource, timeout_for};
use ob_checkq::watch::{KILL_GRACE_ENV, kill_grace_ms, timeout_refusal};
use ob_cli::Env;
use ob_shellview::{invocations, runner_in};
use serde_json::Value;
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

use crate::args::shell::{ShellDeps, ShellInvocation, SystemShell, shell_invocation};
use crate::args::{self, Located, Parse, Parsed, Stop, Target, js_relative};
use crate::queue::{self, Clock, Open, SystemClock, SystemHost, WaitConfig, wait_for_start};
use crate::record::{self, ClaimContext, Class, Ended, Run, redact_command, workspace_class};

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
/// Set by the TypeScript holder that detaches a check for an agent.
const HOLD_ENV: &str = "OVERBRIDGE_CHECK_HOLD";
/// The exit code of a check that never got its turn.
const GAVE_UP: i32 = 75;
/// `DEFAULT_TAIL` of `src/check-output.ts`.
const DEFAULT_TAIL: usize = 40;
/// How long a `git` call that stamps a tree may run.
const GIT_TIMEOUT_MS: u64 = 10_000;
/// How long a `git` call that reads the repo may run (`DEFAULT_TIMEOUT_SECONDS.git`).
const GIT_QUERY_TIMEOUT_MS: u64 = 30_000;
/// The largest `git ls-files` listing read.
const LS_FILES_MAX_BYTES: usize = 256 * 1024 * 1024;
/// How often a child of this flow is looked at.
const POLL_MS: u64 = 5;
/// How often the wait looks for a stop signal while it sleeps.
const SLICE_MS: u64 = 20;
/// `DEFAULT_REQUIRE_CHECK_SCRIPTS`: package scripts that are heavy.
const HEAVY_SCRIPTS: [&str; 10] = [
    "build",
    "test",
    "lint",
    "typecheck",
    "e2e",
    "compile",
    "check",
    "verify",
    "ci",
    "tsc",
];
/// `HEAVY_PROGRAMS` of `src/heavy.ts`.
const HEAVY_PROGRAMS: &[&str] = &[
    "ng",
    "ngc",
    "ng-packagr",
    "nx",
    "tsc",
    "vue-tsc",
    "karma",
    "cypress",
    "playwright",
    "webpack",
    "vite",
    "esbuild",
    "rollup",
    "rspack",
    "turbo",
    "storybook",
    "vitest",
    "jest",
    "bun test",
];
/// `nx` subcommands that only read the project graph or configuration.
const LIGHT_NX: &[&str] = &[
    "graph",
    "show",
    "list",
    "report",
    "reset",
    "daemon",
    "format:check",
    "format:write",
    "format",
    "connect",
    "login",
    "logout",
    "init",
    "--version",
    "-v",
    "--help",
    "-h",
];

#[allow(
    clippy::disallowed_methods,
    reason = "children and signals are polled on the wall clock"
)]
fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn set(vars: &dyn Fn(&str) -> Option<String>, key: &str) -> bool {
    vars(key).is_some_and(|v| !v.is_empty())
}

/// `shellQuote` of `src/util.ts`.
fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));

    if safe {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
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

/// `isLight` of `src/heavy.ts`.
fn is_light(program: &str, args: &[String]) -> bool {
    let first = args
        .iter()
        .find(|a| !a.starts_with('-') || *a == "--version" || *a == "--help");

    if program == "nx" {
        return first.is_some_and(|f| LIGHT_NX.contains(&f.as_str()));
    }

    args.iter().any(|a| a == "--version" || a == "--help")
}

/// `isHeavy` of `src/heavy.ts`: whether the command compiles or runs a whole toolchain.
fn is_heavy(argv: &[String]) -> bool {
    invocations(argv, 0).iter().any(|inv| {
        if inv.is_package_script {
            let script = inv.program.split(':').next().unwrap_or_default();

            return HEAVY_SCRIPTS.contains(&script) && inv.program != "check";
        }

        HEAVY_PROGRAMS.contains(&inv.program.as_str()) && !is_light(&inv.program, &inv.args)
    })
}

fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// `renderOutput` of `src/check-output.ts`: what to print of a finished run's output.
fn render_output(
    output: &str,
    exit: i32,
    quiet: bool,
    tail: Option<usize>,
    grep: Option<&regress::Regex>,
) -> String {
    if exit == 0 && quiet {
        return String::new();
    }

    let text = output.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches(is_js_space).split('\n').collect();
    let kept: Vec<&str> = match grep {
        Some(re) => lines.into_iter().filter(|l| re.find(l).is_some()).collect(),
        None => lines,
    };
    let n = tail.or_else(|| quiet.then_some(DEFAULT_TAIL));
    let cut: &[&str] = match n {
        Some(n) => kept.get(kept.len().saturating_sub(n)..).unwrap_or_default(),
        None => &kept,
    };
    let dropped = kept.len() - cut.len();
    let mut shown: Vec<String> = Vec::new();

    if dropped > 0 {
        shown.push(format!(
            "... {dropped} earlier lines not shown (--tail {})",
            n.unwrap_or(0)
        ));
    }
    shown.extend(cut.iter().map(|l| (*l).to_owned()));

    shown.join("\n")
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
        .filter(|s| !s.is_empty())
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

fn gate_settings(config: &Value) -> GateSettings {
    GateSettings {
        max_load_percent: cq_f64(config, "maxLoadPercent", 300.0),
        max_cpu_percent: cq_f64(config, "maxCpuPercent", 75.0),
        max_parallel: config
            .pointer("/checkQueue/maxParallel")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok()),
        heavy_max_parallel: usize::try_from(cq_u64(config, "heavyMaxParallel", 1)).unwrap_or(1),
        skip_queue_seconds: cq_f64(config, "skipQueueSeconds", 10.0),
    }
}

fn timeout_settings(config: &Value) -> TimeoutSettings {
    let rules: Vec<TimeoutRule> = config
        .pointer("/checkQueue/timeoutRules")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    TimeoutSettings {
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
        |s| {
            s.pointer(&format!("/workspaces/{}/review", pointer_key(ws)))
                .is_some_and(|r| !r.is_null())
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
    inv: ShellInvocation,
    heavy: bool,
    class: Option<Class>,
    timeout_seconds: u64,
    stall_seconds: u64,
    wait_seconds: u64,
    gate: GateSettings,
    caps: Caps,
}

struct Warnings(RefCell<Vec<String>>);

/// The system shell lookups, with its warnings kept for the caller to print.
struct Deps<'a> {
    inner: SystemShell,
    warnings: &'a Warnings,
}

fn ignore(_: &str) {}

/// Drop a result that only says the other side is gone.
fn swallow<T, E>(_: Result<T, E>) {}

impl ShellDeps for Deps<'_> {
    fn capture(&self, command: &str, dir: &Path) -> Result<String, String> {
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
        .any(|r| {
            ["item", "type", "label"]
                .iter()
                .any(|k| r.get(k).is_some_and(|v| !v.is_null()))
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
                Ok(t) => t.config,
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
    let target = args::load(env, located).map_err(|s| stopped(log, s))?;
    let dir = target.dir.to_string_lossy().into_owned();
    let cwd = target.cwd.to_string_lossy().into_owned();
    let bin_dirs = strings(target.config.pointer("/checkQueue/binDirs"));
    let local = with_local_bin(&argv, &cwd, &dir, &bin_dirs, &path_exists);
    let warnings = Warnings(RefCell::new(Vec::new()));
    let deps = Deps {
        inner: SystemShell { warn: ignore },
        warnings: &warnings,
    };
    let inv = shell_invocation(
        &target.repo,
        &target.dir,
        target.shell_spec().as_ref(),
        &local,
        &target.cwd,
        &deps,
    );
    for line in warnings.0.take() {
        log(&line);
    }
    let inv = inv.map_err(|s| stopped(log, s))?;
    let command = argv
        .iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ");

    scope_check(&target.config, &argv, &command, vars, log)?;

    let heavy = is_heavy(&argv);
    let meta = env.meta();
    let estimate = estimate_for(
        &read_estimates(&meta),
        &target.repo,
        &redact_command(&command),
    );
    let limit = timeout_for(
        &timeout_settings(&target.config),
        &command,
        heavy,
        estimate.map(|e| e.run_ms),
    );

    if let Some(too_long) = timeout_refusal(parsed.timeout_seconds, limit.seconds) {
        return Err(refused(log, &too_long));
    }
    let mut notes = Vec::new();
    let class = class_of(env, located, &target, &mut notes).map_err(|s| stopped(log, s))?;

    if parsed.timeout_seconds.is_none() && limit.source != TimeoutSource::Default {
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

    Ok(Plan {
        timeout_seconds: parsed.timeout_seconds.unwrap_or(limit.seconds),
        stall_seconds: cq_u64(config, "stallSeconds", 60),
        wait_seconds: cq_u64(config, "waitSeconds", 900),
        gate: gate_settings(config),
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
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(5);
    let inherited: HashMap<String, String> = vars("NX_SKIP_NX_CACHE")
        .map(|v| ("NX_SKIP_NX_CACHE".to_owned(), v))
        .into_iter()
        .collect();
    let Some(refusal) = scope_refusal(argv, max, &inherited) else {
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

/// The output of a bounded `git` (or other) call, or none when it fails, runs over `timeout_ms` or prints over `max_bytes`.
fn bounded(mut cmd: Command, timeout_ms: u64, max_bytes: usize) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child: Child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        drop(stdout.by_ref().take(limit).read_to_end(&mut buf));
        buf
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => pause(POLL_MS),
            _ => {
                drop(child.kill());
                drop(child.wait());
                break None;
            }
        }
    };
    let bytes = reader.join().ok()?;

    (status?.success() && bytes.len() <= max_bytes)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);

    cmd
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `worktreeTree` of `src/turn-snapshot.ts`: the tree object of the worktree as it is now, tracked and untracked files, built in a
/// throwaway index so the repo's own is never touched.
fn worktree_tree(dir: &Path) -> Option<String> {
    let tmp = std::env::temp_dir().join(format!(
        "overbridge-turn-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&tmp).ok()?;
    let index = tmp.join("index");
    let step = |args: &[&str]| {
        let mut cmd = git(dir);
        cmd.args(args).env("GIT_INDEX_FILE", &index);

        bounded(cmd, GIT_TIMEOUT_MS, 64 * 1024 * 1024)
    };
    // no commit yet: the index then starts empty
    drop(step(&["read-tree", "HEAD"]));
    let tree = step(&["add", "-A", "--", "."])
        .and_then(|_| step(&["write-tree"]))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    drop(std::fs::remove_dir_all(&tmp));

    tree
}

/// `resolveRef`: the commit `reference` names in `dir`.
fn resolve_ref(dir: &Path, reference: &str) -> Option<String> {
    let mut cmd = git(dir);
    cmd.args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{reference}^{{commit}}"));

    bounded(cmd, GIT_QUERY_TIMEOUT_MS, 1024 * 1024)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// The real `git ls-files` and file reads of a worktree.
struct GitWorktree;

impl Worktree for GitWorktree {
    fn ls_files(&self, dir: &str) -> Option<String> {
        let mut cmd = Command::new("git");
        cmd.args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(dir);

        bounded(cmd, GIT_QUERY_TIMEOUT_MS, LS_FILES_MAX_BYTES)
    }

    fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>> {
        std::fs::read(Path::new(dir).join(path)).ok()
    }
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
            return ref_stamp(&tree, self.command, &|r| resolve_ref(self.cwd, r));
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
            left -= slice;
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
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watcher").finish_non_exhaustive()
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

            Some((cause, u64::try_from(*ms).ok().filter(|m| *m > 0)?))
        })
        .collect()
}

fn exit_code_of(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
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

/// The paths and facts a run needs besides its plan.
struct Ctx<'a> {
    meta: &'a Path,
    plan: &'a Plan,
    vars: &'a dyn Fn(&str) -> Option<String>,
    parsed: &'a Parsed,
    /// Whether the run's output is read for the tail a failure replays.
    reuse: bool,
}

fn has_view(p: &Parsed) -> bool {
    p.quiet || p.tail.is_some() || p.grep.is_some()
}

/// A nested check inside a held run: the command runs at once, with no ticket and no history.
fn run_nested(plan: &Plan) -> Result<Outcome, String> {
    let inv = &plan.inv;
    let (program, rest) = inv
        .cmd
        .split_first()
        .ok_or_else(|| "empty command".to_owned())?;
    let status = Command::new(program)
        .args(rest)
        .current_dir(&inv.cwd)
        .envs(inv.env.iter().map(|(k, v)| (k, v)))
        .status()
        .map_err(|e| format!("{program}: {e}"))?;

    Ok(Outcome {
        code: exit_code_of(status),
        tail: String::new(),
        output: String::new(),
    })
}

/// The ticket of a check, queued now.
fn ticket_for(plan: &Plan, queued_at_ms: i64) -> Ticket {
    Ticket {
        pid: i64::from(std::process::id()),
        ws: plan.target.ws.clone(),
        repo: plan.target.repo.clone(),
        command: plan.command.clone(),
        queued_at_ms,
        priority: plan.class.as_ref().map(|c| c.name.clone()),
        rank: plan.class.as_ref().map(|c| c.rank),
        icon: plan.class.as_ref().map(|c| c.icon.clone()),
        heavy: plan.heavy.then_some(true),
        run_pid: None,
        running_since_ms: None,
        hold: None,
    }
}

fn append_history(meta: &Path, run: &Run<'_>) {
    // best effort, as `recordCheck`: the exit code never depends on the history
    drop(record::record_run(&meta.join("history"), run));
}

/// Queue, wait for the turn and run the command, recording the run. Returns the exit code, or the signal's when one stopped it.
fn queued(ctx: &Ctx<'_>, log: &mut dyn FnMut(&str)) -> Result<Outcome, Exit> {
    let dir = ctx.meta.join("check-queue");
    let grace = kill_grace_ms((ctx.vars)(KILL_GRACE_ENV).as_deref());
    let watcher = Watcher::start(grace);
    let result = queued_with(ctx, &dir, grace, &watcher, log);
    let signo = watcher.signo();
    watcher.finish();

    match result {
        Ok(outcome) if signo == 0 => Ok(outcome),
        Ok(_) | Err(None) => Err(Exit::Code(128 + signo)),
        Err(Some(exit)) => Err(exit),
    }
}

/// `Err(None)` is a stop by signal: the ticket is already gone and the run recorded as killed.
#[allow(
    clippy::too_many_lines,
    reason = "one run, from ticket to record, read top to bottom as runCheck is"
)]
fn queued_with(
    ctx: &Ctx<'_>,
    dir: &Path,
    grace: u64,
    watcher: &Watcher,
    log: &mut dyn FnMut(&str),
) -> Result<Outcome, Option<Exit>> {
    let plan = ctx.plan;
    let meta = ctx.meta;
    let repo = &plan.target.repo;
    let shared = &watcher.shared;
    std::fs::create_dir_all(dir).map_err(|e| Some(refused(log, &e.to_string())))?;
    let queued_at = system_clock_ms();
    let me = ticket_for(plan, queued_at);
    let file = dir.join(ticket_name(&me));
    queue::write_ticket(&file, &me).map_err(|e| Some(refused(log, &e.to_string())))?;

    let waits: RefCell<queue::WaitsMs> = RefCell::default();
    let open: Cell<Option<Open>> = Cell::new(None);
    let killed = |started: Option<i64>, exit: i32, run_pid: i64| {
        if run_pid > 0 {
            kill_group(run_pid, grace);
        }
        let now = system_clock_ms();
        let mut w = waits.borrow().clone();
        if let (None, Some(o)) = (started, open.get()) {
            w = queue::add_waits(&w, &queue::WaitsMs::from([(o.cause, now - o.at_ms)]));
        }
        let waits_ms = record_waits(&w);
        append_history(
            meta,
            &Run {
                ticket: &me,
                started_ms: started.unwrap_or(now),
                ended_ms: started.map(|_| now),
                exit: i64::from(exit),
                waits_ms: &waits_ms,
                ended: Ended::Killed,
            },
        );
        queue::leave(dir, &me);
    };

    let cfg = &plan.gate;
    let estimate = estimate_for(&read_estimates(meta), repo, &redact_command(&plan.command))
        .map(|e| (e.run_ms, e.runs));
    let quick = skips_queue(estimate, cfg) && !(plan.heavy && cfg.heavy_max_parallel > 0);

    if !quick {
        let wait_cfg = WaitConfig {
            dir,
            settings: cfg,
            wait_seconds: plan.wait_seconds,
            deadline_ms: queued_at
                + i64::try_from(plan.wait_seconds.saturating_mul(1_000)).unwrap_or(i64::MAX),
            redact: redact_command,
        };
        let clock = StopClock { stop: shared };
        let q_env = queue::Env {
            clock: &clock,
            host: &SystemHost,
        };
        let outcome = wait_for_start(
            &me,
            &wait_cfg,
            &q_env,
            &mut |line| {
                if shared.signo.load(Ordering::SeqCst) == 0 {
                    log(line);
                }
            },
            &mut |w, o| {
                if shared.signo.load(Ordering::SeqCst) == 0 {
                    *waits.borrow_mut() = w.clone();
                    open.set(o);
                }
            },
        );

        if watcher.signo() != 0 {
            killed(None, 128 + watcher.signo(), 0);

            return Err(None);
        }
        if !outcome.started {
            let now = system_clock_ms();
            let waits_ms = record_waits(&outcome.waits_ms);
            append_history(
                meta,
                &Run {
                    ticket: &me,
                    started_ms: now,
                    ended_ms: None,
                    exit: i64::from(GAVE_UP),
                    waits_ms: &waits_ms,
                    ended: Ended::Exited {
                        nx: None,
                        limit_seconds: None,
                    },
                },
            );
            queue::leave(dir, &me);

            return Ok(Outcome {
                code: GAVE_UP,
                tail: String::new(),
                output: String::new(),
            });
        }
    }

    let started = system_clock_ms();
    let who = Who {
        ws: &plan.target.ws,
        repo,
        review: is_review(meta, &plan.target.ws),
        heavy: plan.heavy,
    };
    let mut env = check_env(&plan.caps, &who, meta, ctx.vars);
    env.extend(plan.inv.env.iter().cloned());
    env.push((HELD_ENV.to_owned(), "1".to_owned()));
    let view = has_view(ctx.parsed);
    let spec = RunSpec {
        cmd: plan.inv.cmd.clone(),
        cwd: Some(plan.inv.cwd.clone()),
        env,
        stdout_file: None,
        capture: view || ctx.reuse,
        silent: view,
        keep_output: view,
    };
    let limits = Limits {
        timeout_seconds: plan.timeout_seconds,
        stall_seconds: plan.stall_seconds,
        kill_grace_ms: grace,
    };
    let held = Ticket {
        running_since_ms: Some(started),
        ..me.clone()
    };
    let ran = run_held(
        &spec,
        limits,
        |pid| {
            let pid = i64::from(pid);
            shared.run_pid.store(pid, Ordering::SeqCst);
            let running = Ticket {
                run_pid: Some(pid),
                ..held
            };
            drop(queue::write_ticket(&file, &running));

            if shared.signo.load(Ordering::SeqCst) != 0 {
                kill_group(pid, grace);
            }
        },
        &system_clock_ms,
    );
    let ended = system_clock_ms();
    let run_pid = shared.run_pid.swap(0, Ordering::SeqCst);

    if watcher.signo() != 0 {
        killed(Some(started), 128 + watcher.signo(), run_pid);

        return Err(None);
    }
    let RunResult {
        code,
        stop_message,
        tail,
        output,
        ..
    } = match ran {
        Ok(r) => r,
        Err(e) => {
            queue::leave(dir, &me);

            return Err(Some(refused(
                log,
                &format!("{}: {e}", plan.inv.cmd.first().map_or("", String::as_str)),
            )));
        }
    };
    if let Some(message) = stop_message {
        log(&format!("overbridge check: {message}: {}", plan.command));
    }
    let waits_ms = record_waits(&waits.borrow());
    append_history(
        meta,
        &Run {
            ticket: &me,
            started_ms: started,
            ended_ms: Some(ended),
            exit: i64::from(code),
            waits_ms: &waits_ms,
            ended: Ended::Exited {
                nx: None,
                limit_seconds: Some(plan.timeout_seconds),
            },
        },
    );
    // a run that fails fast (a config error, a missing dependency) says nothing about how long a real run takes
    if code == 0 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "a run's length in ms fits f64 exactly"
        )]
        record_run_time(
            meta,
            repo,
            &redact_command(&plan.command),
            (ended - started) as f64,
        );
    }
    queue::leave(dir, &me);

    Ok(Outcome {
        code,
        tail,
        output: output.unwrap_or_default(),
    })
}

/// `replay` of `checkOnce`: the exit code of a check that already passed, or failed, on exactly this content.
#[allow(clippy::cast_precision_loss, reason = "epoch ms fit f64 exactly")]
#[expect(
    clippy::too_many_arguments,
    reason = "the process boundary, environment and clock are injected one by one"
)]
fn replay(
    meta: &Path,
    plan: &Plan,
    stamp: Option<&str>,
    pass_dir: &str,
    scope: ReplayScope,
    failures_since_ms: f64,
    log: &mut dyn FnMut(&str),
) -> Option<i32> {
    let (repo, command) = (&plan.target.repo, &plan.command);
    let stamp = stamp?;

    if passed_on(&read_passes(meta), repo, command, stamp, pass_dir) {
        log(&format!(
            "overbridge check: already passed on {}, not running it again (--force runs it anyway): {command}",
            scope.text()
        ));

        return Some(0);
    }
    let now = system_clock_ms() as f64;
    let failures = read_failures(meta);
    let cached = failed_on(&failures, repo, command, stamp, pass_dir, now)?;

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
#[allow(clippy::cast_precision_loss, reason = "epoch ms fit f64 exactly")]
fn record_outcome(
    meta: &Path,
    plan: &Plan,
    stamp: &str,
    after: Option<&str>,
    pass_dir: &str,
    out: &Outcome,
) {
    let (repo, command) = (&plan.target.repo, &plan.command);
    let code = i64::from(out.code);
    let now = system_clock_ms() as f64;

    if should_record(code, Some(stamp), after) {
        record_pass(meta, repo, command, stamp, now, pass_dir);
        record_failure(meta, repo, command, None, pass_dir);
    } else if after == Some(stamp) && replayable_failure(code, &out.tail) {
        let failure = Failure {
            tree: stamp.to_owned(),
            at_ms: now,
            exit: code,
            tail: out.tail.clone(),
        };
        record_failure(meta, repo, command, Some(failure), pass_dir);
    } else if after == Some(stamp) && code > 0 && code < i64::from(GAVE_UP) {
        // the command ran to an end that cannot be replayed: an older failure on this tree no longer stands
        record_failure(meta, repo, command, None, pass_dir);
    }
}

/// Run `overbridge check [repo] -- <cmd>`: `args` are the words after `check`, `vars` reads the environment, `log` gets each line
/// for stderr (without its newline). The command's own output goes straight to this process's stdout and stderr, so `out` is not written.
pub fn run(
    env: &Env,
    args: &[String],
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
    _out: &mut dyn Write,
) -> Exit {
    let parsed = match args::parse(args) {
        Parse::Run(p) => p,
        Parse::Fallback => return Exit::Fallback,
        Parse::Refuse(message) => return refused(log, &message),
    };

    if set(vars, "CLAUDECODE") || set(vars, HOLD_ENV) {
        return Exit::Fallback;
    }
    let located = match args::locate(env, &parsed) {
        Ok(l) => l,
        Err(stop) => return stopped(log, stop),
    };

    if let Some(runner) = runner_refusal(&parsed.command.join(" ")) {
        return refused(log, &runner);
    }
    if let Some(chained) = chain_refusal(&parsed.command, &located.repo) {
        return refused(log, &chained);
    }
    let plan = match plan(env, &parsed, &located, vars, log) {
        Ok(p) => p,
        Err(exit) => return exit,
    };

    match finish(env, &parsed, &plan, vars, log) {
        Ok(code) | Err(Exit::Code(code)) => Exit::Code(code),
        Err(Exit::Fallback) => Exit::Fallback,
    }
}

/// From the stamps to the last line: reuse, the run, the records and the printed output.
fn finish(
    env: &Env,
    parsed: &Parsed,
    plan: &Plan,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> Result<i32, Exit> {
    let meta = env.meta();
    let config = &plan.target.config;
    let command = &plan.command;
    let inputs = config
        .get("checkInputs")
        .and_then(|i| i.get(command.as_str()))
        .map(|g| strings(Some(g)));
    let reads_ref = reads_a_ref(command);
    let ref_reuse = reads_ref
        && inputs.is_none()
        && config
            .pointer("/checkQueue/reuseRefChecks")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    let stamper = Stamper {
        worktree: &plan.target.dir,
        cwd: &plan.inv.cwd,
        command,
        inputs,
        ref_reuse,
    };
    let stamp = if parsed.force || (reads_ref && !ref_reuse) {
        None
    } else {
        stamper.current()
    };

    if stamper.inputs.is_some() && !parsed.force && stamp.is_none() && !reads_ref {
        log(&format!(
            "overbridge check: check-inputs for this command matched no readable file (or git ls-files failed), so it runs without reuse: {command}"
        ));
    }
    let pass_dir = js_relative(&plan.target.dir, &plan.inv.cwd);
    let scope = if stamper.inputs.is_some() {
        ReplayScope::Inputs
    } else {
        ReplayScope::Tree
    };
    let since = if parsed.fresh { f64::INFINITY } else { 0.0 };

    if let Some(code) = replay(&meta, plan, stamp.as_deref(), &pass_dir, scope, since, log) {
        return Ok(code);
    }
    let view = has_view(parsed);
    let piped = set(vars, CAPTURE_ENV)
        || (!std::io::stdout().is_terminal() && !std::io::stderr().is_terminal());
    let reuse = stamp.is_some() && piped;
    let ctx = Ctx {
        meta: &meta,
        plan,
        vars,
        parsed,
        reuse,
    };
    let started = system_clock_ms();
    let outcome = if set(vars, HELD_ENV) {
        run_nested(plan).map_err(|e| refused(log, &e))?
    } else {
        queued(&ctx, log)?
    };
    let code = outcome.code;
    let after = stamp.as_deref().and_then(|_| stamper.current());

    if let Some(st) = stamp.as_deref() {
        record_outcome(&meta, plan, st, after.as_deref(), &pass_dir, &outcome);
    }

    if view {
        let grep = parsed
            .grep
            .as_deref()
            .and_then(|g| args::compile_grep(g).ok());
        let tail = parsed.tail.and_then(|t| usize::try_from(t).ok());
        let shown = render_output(&outcome.output, code, parsed.quiet, tail, grep.as_ref());

        if !shown.is_empty() {
            log(&shown);
        }
        if code == 0 && parsed.quiet {
            #[allow(
                clippy::cast_precision_loss,
                reason = "a run's length in ms fits f64 exactly"
            )]
            let seconds = ((system_clock_ms() - started) as f64 / 1_000.0 + 0.5).floor();
            log(&format!("overbridge check passed in {seconds}s: {command}"));
        }
    }
    if code != 0 {
        log(&failure_marker(
            failure_kind(i64::from(code), command),
            false,
        ));
    }

    Ok(code)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[rstest]
    #[case("a\nb\n", 0, false, None, None, "a\nb")]
    #[case("a\nb\n", 0, true, None, None, "")]
    #[case("a\r\nb\rc\n\n", 1, false, None, None, "a\nb\nc")]
    #[case(
        "1\n2\n3\n4\n",
        1,
        false,
        Some(2),
        None,
        "... 2 earlier lines not shown (--tail 2)\n3\n4"
    )]
    #[case(
        "keep 1\ndrop\nkeep 2\n",
        1,
        false,
        None,
        Some("keep"),
        "keep 1\nkeep 2"
    )]
    #[case(
        "keep 1\ndrop\nkeep 2\n",
        1,
        false,
        Some(1),
        Some("keep"),
        "... 1 earlier lines not shown (--tail 1)\nkeep 2"
    )]
    #[case("", 1, false, None, None, "")]
    fn renders_output(
        #[case] output: &str,
        #[case] exit: i32,
        #[case] quiet: bool,
        #[case] tail: Option<usize>,
        #[case] grep: Option<&str>,
        #[case] want: &str,
    ) {
        let re = grep.map(|g| args::compile_grep(g).unwrap());

        assert_eq!(render_output(output, exit, quiet, tail, re.as_ref()), want);
    }

    #[test]
    fn a_failing_quiet_run_shows_the_last_forty_lines() {
        let output = (1..=50)
            .map(|i| format!("line {i}\n"))
            .collect::<Vec<_>>()
            .concat();
        let shown = render_output(&output, 1, true, None, None);

        assert_eq!(
            shown.lines().next(),
            Some("... 10 earlier lines not shown (--tail 40)")
        );
        assert_eq!(shown.lines().last(), Some("line 50"));
    }

    #[rstest]
    #[case("nx run web:test", true)]
    #[case("nx graph", false)]
    #[case("nx show projects", false)]
    #[case("nx", true)]
    #[case("tsc --noEmit", true)]
    #[case("tsc --version", false)]
    #[case("vitest run a.ts", true)]
    #[case("bun test", true)]
    #[case("pnpm test", true)]
    #[case("pnpm test:unit", true)]
    #[case("pnpm dev", false)]
    #[case("echo hi", false)]
    #[case("sh -c vitest", true)]
    fn knows_heavy_commands(#[case] command: &str, #[case] heavy: bool) {
        assert_eq!(is_heavy(&words(command)), heavy, "{command}");
    }

    #[rstest]
    #[case(
        "npx vitest",
        Some(
            "`npx` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
        )
    )]
    #[case(
        "pnpm dlx tsc",
        Some(
            "`pnpm dlx` downloads and runs unpinned code: use a tool that is already installed (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
        )
    )]
    #[case("vitest run", None)]
    fn bans_package_runners(#[case] command: &str, #[case] want: Option<&str>) {
        assert_eq!(runner_refusal(command).as_deref(), want);
    }

    #[rstest]
    #[case("a", "a")]
    #[case("a b", "'a b'")]
    #[case("it's", "'it'\\''s'")]
    #[case("", "''")]
    #[case("--x=y/z.sh", "--x=y/z.sh")]
    fn quotes_like_typescript(#[case] arg: &str, #[case] want: &str) {
        assert_eq!(shell_quote(arg), want);
    }

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();

        move |k| map.get(k).cloned()
    }

    fn pairs(env: &[(String, String)]) -> Vec<(&str, &str)> {
        env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    const CAPS: Caps = Caps {
        threads: 2,
        heavy_threads: 1,
        heavy_memory_mb: 4096,
    };

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a test builder: each flag is one independent fact"
    )]
    fn who(heavy: bool, review: bool) -> Who<'static> {
        Who {
            ws: "w",
            repo: "app",
            review,
            heavy,
        }
    }

    #[test]
    fn caps_every_tool_and_shares_one_nx_cache_per_repo() {
        let env = check_env(&CAPS, &who(false, false), Path::new("/m"), &vars(&[]));

        assert_eq!(
            pairs(&env),
            vec![
                ("NX_DAEMON", "false"),
                ("NX_PARALLEL", "2"),
                ("NG_BUILD_MAX_WORKERS", "2"),
                ("GOMAXPROCS", "2"),
                ("UV_THREADPOOL_SIZE", "2"),
                ("VITEST_MAX_WORKERS", "2"),
                ("NX_CACHE_DIRECTORY", "/m/nx-cache/app"),
            ]
        );
    }

    #[test]
    fn a_review_workspace_gets_its_own_cache_and_a_heavy_run_its_own_width_and_memory() {
        let env = check_env(
            &CAPS,
            &who(true, true),
            Path::new("/m"),
            &vars(&[("NODE_OPTIONS", "--trace-warnings")]),
        );

        assert_eq!(
            pairs(&env),
            vec![
                ("NX_DAEMON", "false"),
                ("NX_PARALLEL", "1"),
                ("NG_BUILD_MAX_WORKERS", "1"),
                ("GOMAXPROCS", "1"),
                ("UV_THREADPOOL_SIZE", "1"),
                ("VITEST_MAX_WORKERS", "1"),
                ("NX_CACHE_DIRECTORY", "/m/nx-cache/app/w"),
                ("NODE_OPTIONS", "--trace-warnings --max-old-space-size=4096"),
            ]
        );
    }

    #[test]
    fn an_exported_cache_stays_and_zero_threads_adds_only_memory() {
        let kept = check_env(
            &CAPS,
            &who(false, false),
            Path::new("/m"),
            &vars(&[("NX_CACHE_DIRECTORY", "/mine")]),
        );
        let zero = Caps {
            threads: 0,
            heavy_threads: 0,
            ..CAPS
        };
        let heavy = check_env(&zero, &who(true, false), Path::new("/m"), &vars(&[]));
        let own = check_env(
            &CAPS,
            &who(true, false),
            Path::new("/m"),
            &vars(&[("NODE_OPTIONS", "--max-old-space-size=100")]),
        );

        assert!(!pairs(&kept).iter().any(|(k, _)| *k == "NX_CACHE_DIRECTORY"));
        assert_eq!(
            pairs(&heavy),
            vec![("NODE_OPTIONS", "--max-old-space-size=4096")]
        );
        assert!(!pairs(&own).iter().any(|(k, _)| *k == "NODE_OPTIONS"));
    }

    #[test]
    fn waits_convert_to_the_records_unsigned_form() {
        let waits = queue::WaitsMs::from([
            (queue::WaitCause::Parallel, 1_500),
            (queue::WaitCause::Queue, 20),
            (queue::WaitCause::Cpu, 0),
            (queue::WaitCause::Load, -5),
        ]);
        let want = record::WaitsMs::from([
            (record::WaitCause::Queue, 20),
            (record::WaitCause::Parallel, 1_500),
        ]);

        assert_eq!(record_waits(&waits), want);
    }
}
