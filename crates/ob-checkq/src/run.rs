//! Run supervision: the command in its own process group, the watchdog loop and the KILL escalation.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_proc::ProcFs;
use rustix::process::{Pid, Signal, kill_process, kill_process_group, test_kill_process_group};
use thiserror::Error;

use crate::cgroup::{self, Scope, Usage};
use crate::gpu::Meter;
use crate::jobserver::{Broker, Jobs};
use crate::sccache;
use crate::ticket::{QueueOverrides, Ticket, file_name, read_tickets};
use crate::watch::{StopReason, Watchdog, advance, exit_for};

/// Longest the supervisor waits to drain an output pipe after the run ended: a grandchild may keep it open.
const TEE_SETTLE_MS: u64 = 2_000;
/// How long a group gets to die after SIGKILL.
const KILL_WAIT_MS: u64 = 2_000;
const TICK_MS: u64 = 20;
const POLL_MS: u64 = 10;
const PS_TIMEOUT_MS: u64 = 5_000;

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn system_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |data| {
            i64::try_from(data.as_millis()).unwrap_or(i64::MAX)
        })
}

const fn is_js_whitespace(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

/// The last `num` UTF-16 units of `text`; may split a surrogate pair.
fn last_units(text: &str, num: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= num {
        return text.to_owned();
    }
    String::from_utf16_lossy(units.get(units.len().saturating_sub(num)..).unwrap_or(&[]))
}

/// The last `lines` lines (at most `chars`) of what a run printed, fed in byte chunks.
#[derive(Debug)]
pub struct TailBuffer {
    text: String,
    pending: Vec<u8>,
    lines: usize,
    chars: usize,
}

/// Decode as much of `bytes` as is valid, replacing bad bytes; the unfinished tail of a split character is returned undecoded.
fn decode_lossy(bytes: &[u8]) -> (String, &[u8]) {
    let mut decoded = String::new();
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(string) => {
                decoded.push_str(string);
                return (decoded, &[]);
            }
            Err(error) => {
                let (valid, after) = rest.split_at(error.valid_up_to());
                decoded.push_str(&String::from_utf8_lossy(valid));
                let Some(len) = error.error_len() else {
                    return (decoded, after);
                };
                decoded.push('\u{fffd}');
                rest = after.get(len..).unwrap_or(&[]);
            }
        }
    }
}

/// Append `chunk`, keeping only the last `keep` bytes.
fn append_capped(all: &mut Vec<u8>, chunk: &[u8], keep: usize) {
    all.extend_from_slice(chunk);
    let excess = all.len().saturating_sub(keep);
    all.drain(..excess);
}

impl TailBuffer {
    /// An empty buffer that keeps `lines` lines of at most `chars` characters.
    #[must_use]
    pub const fn new(lines: usize, chars: usize) -> Self {
        Self {
            text: String::new(),
            pending: Vec::new(),
            lines,
            chars,
        }
    }

    /// Add output bytes; a multi-byte character split across chunks is held until its rest arrives.
    pub fn push_bytes(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        let (decoded, rest) = decode_lossy(&self.pending);
        self.pending = rest.to_vec();
        self.push(&decoded);
    }

    pub fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        let buffer = self.chars.saturating_mul(4);

        if self.text.encode_utf16().count() > buffer {
            self.text = last_units(&self.text, buffer);
        }
    }

    /// The last lines, line ends normalised to `\n` and trailing whitespace dropped.
    pub fn tail(&self) -> String {
        let normal = self.text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = normal
            .trim_end_matches(is_js_whitespace)
            .split('\n')
            .collect();
        let kept = lines
            .get(lines.len().saturating_sub(self.lines)..)
            .unwrap_or(&[])
            .join("\n");
        last_units(&kept, self.chars)
    }
}

/// `[[dd-]hh:]mm:ss` on Linux, `mm:ss.cc` on macOS, in milliseconds. `None` when it is not a time.
fn parse_cpu_time(text: &str) -> Option<u64> {
    let text = text.trim();
    let (days, rest) = match text.split_once('-') {
        Some((data, res)) => (digits(data)?, res),
        None => (0, text),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, minutes, millis) = match parts.as_slice() {
        [msg, string] => (0, digits(msg)?, millis_of(string)?),
        [hash, msg, string] => (digits(hash)?, digits(msg)?, millis_of(string)?),
        _ => return None,
    };
    let hours_total = days.saturating_mul(24).saturating_add(hours);
    Some(
        hours_total
            .saturating_mul(60)
            .saturating_add(minutes)
            .saturating_mul(60_000)
            .saturating_add(millis),
    )
}

fn digits(string: &str) -> Option<u64> {
    (!string.is_empty() && string.bytes().all(|right| right.is_ascii_digit()))
        .then(|| string.parse().ok())?
}

/// `ss` or `ss.fff` in milliseconds; digits past the third decimal are dropped.
fn millis_of(string: &str) -> Option<u64> {
    match string.split_once('.') {
        Some((whole, frac)) => {
            let secs = digits(whole)?;
            digits(frac)?;
            let fraction: String = frac.chars().chain("000".chars()).take(3).collect();
            secs.saturating_mul(1_000).checked_add(digits(&fraction)?)
        }
        None => digits(string)?.checked_mul(1_000),
    }
}

/// The one real sleep of the supervisor: its loops poll the wall clock.
pub fn pause(ms: u64) {
    thread::park_timeout(Duration::from_millis(ms));
}

/// One live process of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupMember {
    pub cpu_ms: u64,
}

/// The live members of group `pgid` in the `/proc` at `fs`.
fn members_from_proc(fs: &ProcFs, pgid: u32) -> Option<Vec<GroupMember>> {
    let members = fs.try_group_members(pgid)?;

    Some(
        members
            .into_iter()
            .map(|member| GroupMember {
                cpu_ms: Duration::try_from_secs_f64(member.cpu_seconds)
                    .map_or(0, |cpu| u64::try_from(cpu.as_millis()).unwrap_or(u64::MAX)),
            })
            .collect(),
    )
}

fn parse_group_line(line: &str, pgid: i32) -> Option<GroupMember> {
    let mut fields = line.split_whitespace();
    let (group, state, time) = (fields.next()?, fields.next()?, fields.next()?);
    if fields.next().is_some() {
        return None;
    }
    let cpu_ms = parse_cpu_time(time)?;
    digits(group)?;
    (group.parse::<i32>() == Ok(pgid) && !state.starts_with('Z')).then_some(GroupMember { cpu_ms })
}

/// `ps -A -o pgid=,stat=,time=`, for a system with no `/proc`; `None` when `ps` fails or takes over 5 s.
fn members_from_ps(pgid: i32) -> Option<Vec<GroupMember>> {
    let mut command = Command::new("ps");
    command.args(["-A", "-o", "pgid=,stat=,time="]);
    let output =
        ob_spawn::output_within(&mut command, Duration::from_millis(PS_TIMEOUT_MS)).ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && !text.is_empty()).then(|| {
        text.lines()
            .filter_map(|lhs_line| parse_group_line(lhs_line, pgid))
            .collect()
    })
}

/// The live processes of group `pgid`; `None` when neither `/proc` nor `ps` can be read.
#[must_use]
pub fn group_members(pgid: i32) -> Option<Vec<GroupMember>> {
    if Path::new("/proc/self").exists() {
        u32::try_from(pgid)
            .ok()
            .and_then(|pgid| members_from_proc(&ProcFs::new("/proc"), pgid))
    } else {
        members_from_ps(pgid)
    }
}

fn group_pid(pgid: i64) -> Option<Pid> {
    i32::try_from(pgid)
        .ok()
        .filter(|pred| *pred > 0)
        .and_then(Pid::from_raw)
}

/// True while any non-zombie process is in the group, even after its leader exits.
#[must_use]
pub fn group_alive(pgid: i64) -> bool {
    let Some(leader) = group_pid(pgid) else {
        return false;
    };
    group_members(leader.as_raw_nonzero().get()).map_or_else(
        || test_kill_process_group(leader).is_ok(),
        |members| !members.is_empty(),
    )
}

/// Total CPU milliseconds used so far by the live processes of group `pgid`.
#[must_use]
pub fn group_cpu_ms(pgid: i64) -> u64 {
    group_pid(pgid)
        .and_then(|pid| group_members(pid.as_raw_nonzero().get()))
        .map_or(0, |members| {
            members
                .iter()
                .fold(0, |sum, msg| u64::saturating_add(sum, msg.cpu_ms))
        })
}

/// Send `signal` to the group; a group that is already gone is not an error.
pub fn signal_group(pgid: i64, signal: Signal) {
    if let Some(pid) = group_pid(pgid) {
        kill_process_group(pid, signal).unwrap_or_default();
    }
}

/// `ms` from now; an unrepresentable instant falls back to now, which ends any wait at once.
fn deadline_after(ms: u64) -> Instant {
    let now = Instant::now();

    now.checked_add(Duration::from_millis(ms)).unwrap_or(now)
}

/// TERM the group so it can clean up, then KILL whatever is left after `grace_ms`, and wait for it to die.
pub fn kill_group(pgid: i64, grace_ms: u64) {
    signal_group(pgid, Signal::TERM);
    let deadline = deadline_after(grace_ms);
    while group_alive(pgid) && Instant::now() < deadline {
        pause(POLL_MS);
    }
    signal_group(pgid, Signal::KILL);
    let dead_by = deadline_after(KILL_WAIT_MS);
    while group_alive(pgid) && Instant::now() < dead_by {
        pause(POLL_MS);
    }
}

/// What to run.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub cmd: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Added to the supervisor's own environment.
    pub env: Vec<(String, String)>,
    /// Stdout goes to this file (created or truncated) instead of the terminal.
    pub stdout_file: Option<PathBuf>,
    /// Pipe the output through the tail buffer (stderr always, stdout unless it goes to a file).
    pub capture: bool,
    /// With `capture`: keep the output off the terminal.
    pub silent: bool,
    /// With `capture`: also keep what the run printed (the last [`Limits::keep_bytes`] bytes) in [`Finished::output`].
    pub keep_output: bool,
    pub usage_report: Option<PathBuf>,
    /// The job budget the run shares with the other checks.
    pub jobs: Option<Jobs>,
    pub compiles: Compiles,
}

/// Where a run's compile work burns CPU, which the stall detector counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compiles {
    /// In the run's own process group.
    #[default]
    InGroup,
    /// Also in the sccache server, outside it.
    InServer,
}

fn run_cpu_ms(group: i64, compiles: Compiles) -> u64 {
    let server = match compiles {
        Compiles::InGroup => 0,
        Compiles::InServer => sccache::server_cpu_ms(),
    };

    group_cpu_ms(group).saturating_add(server)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub timeout_seconds: u64,
    pub stall_seconds: u64,
    pub kill_grace_ms: u64,
    /// Lines of output a failed run replays.
    pub tail_lines: usize,
    /// Characters of output a failed run replays.
    pub tail_chars: usize,
    /// Bytes of a run's output kept when the launch asks for it: the end is what matters.
    pub keep_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// The command's own exit code, `128 + signo` when a signal ended it, or 124 or 137 when the watchdog stopped it.
    pub code: i32,
    pub stopped: Option<StopReason>,
    /// Why the watchdog stopped the run, for the caller to print.
    pub stop_message: Option<String>,
    pub tail: String,
    /// What the run printed, when the spec asked to keep it.
    pub output: Option<String>,
    pub usage: Option<Usage>,
    /// The scope of a measured run, for a caller that kills it.
    pub scope: Option<Scope>,
}

type Kept = Arc<Mutex<Vec<u8>>>;

fn exit_code_of(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|string| 128_i32.saturating_add(string)))
        .unwrap_or(1)
}

fn tee(
    mut from: impl Read + Send + 'static,
    tail: Arc<Mutex<TailBuffer>>,
    keep: Option<Kept>,
    keep_bytes: usize,
    mut to: Option<Box<dyn Write + Send>>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0_u8; 8192];
        while let Ok(num) = from.read(&mut buf) {
            let Some(chunk) = buf.get(..num).filter(|ch| !ch.is_empty()) else {
                break;
            };
            if let Some(out) = to.as_mut() {
                drop(out.write_all(chunk).and_then(|()| out.flush()));
            }
            if let Ok(mut item) = tail.lock() {
                item.push_bytes(chunk);
            }
            if let Some(all) = keep.as_ref()
                && let Ok(mut all) = all.lock()
            {
                append_capped(&mut all, chunk, keep_bytes);
            }
        }
    })
}

fn settle(handle: Option<JoinHandle<()>>) {
    let Some(hash) = handle else { return };
    let deadline = deadline_after(TEE_SETTLE_MS);
    while !hash.is_finished() && Instant::now() < deadline {
        pause(POLL_MS);
    }
    if hash.is_finished() {
        drop(hash.join());
    }
}

fn spawn(spec: &Launch) -> io::Result<Child> {
    let (program, args) = spec
        .cmd
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(spec.env.iter().map(|(key, value)| (key, value)))
        .process_group(0);
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    command.stdin(Stdio::inherit());
    match &spec.stdout_file {
        Some(file) => command.stdout(Stdio::from(fs::File::create(file)?)),
        None if spec.capture => command.stdout(Stdio::piped()),
        None => command.stdout(Stdio::inherit()),
    };
    command.stderr(if spec.capture {
        Stdio::piped()
    } else {
        Stdio::inherit()
    });
    ob_meter::count_spawn(program, args);
    command.spawn()
}

/// The run's jobserver, and the launch that points cargo at it, when it shares a job budget.
fn with_jobs(spec: &Launch) -> (Option<Broker>, Option<Launch>) {
    let broker = spec.jobs.as_ref().and_then(Broker::start);
    let launch = broker.as_ref().map(|broker| {
        let mut env = spec.env.clone();
        env.push(broker.env());

        Launch {
            env,
            ..spec.clone()
        }
    });

    (broker, launch)
}

/// The launch wrapped in its own cgroup scope, when it is measured and a scope can be made.
fn in_scope(spec: &Launch) -> Option<Launch> {
    let report = spec.usage_report.as_deref()?;
    // macOS drops `DYLD_*` at a protected binary such as `/usr/bin/time`, so such a run goes unmeasured
    let dyld = |key: &str| key.starts_with("DYLD_");
    if cfg!(target_os = "macos")
        && (spec.env.iter().any(|(key, _)| dyld(key))
            || std::env::vars_os().any(|(key, _)| key.to_str().is_some_and(dyld)))
    {
        return None;
    }
    let cmd = cgroup::resolved(&spec.cmd, spec.cwd.as_deref(), &spec.env)?;
    let cmd = cgroup::scoped(&cmd, report)?;

    Some(Launch {
        cmd,
        ..spec.clone()
    })
}

/// Only a scoped run has a cgroup to tell its processes by.
fn metered(spec: &Launch, scoped: bool) -> Option<Meter> {
    spec.usage_report
        .clone()
        .filter(|_| scoped)
        .and_then(Meter::start)
}

/// What the run reported, with the GPU time sampled beside it.
fn measured(spec: &Launch, gpu_ms: Option<u64>) -> Option<Usage> {
    let usage = spec.usage_report.as_deref().and_then(cgroup::take)?;

    Some(Usage { gpu_ms, ..usage })
}

/// Run the command in its own process group and watch it until it exits, times out or stalls.
///
/// A stopped run's group gets TERM, then KILL after `kill_grace_ms`, and the result carries
/// 124 or 137. `on_start` gets the group leader's pid.
///
/// # Errors
///
/// Returns the I/O error when the command cannot be spawned or its output cannot be read.
pub fn supervise(
    spec: &Launch,
    limits: Limits,
    on_start: impl FnOnce(u32),
    clock: &dyn Fn() -> i64,
) -> io::Result<Finished> {
    // the broker serves tokens until the run is over
    let (_broker, shared) = with_jobs(spec);
    let spec = shared.as_ref().unwrap_or(spec);
    let scoped = in_scope(spec);
    let mut child = spawn(scoped.as_ref().unwrap_or(spec))?;
    let pid = child.id();
    on_start(pid);
    let group = i64::from(pid);

    let tail = Arc::new(Mutex::new(TailBuffer::new(
        limits.tail_lines,
        limits.tail_chars,
    )));
    let keep: Option<Kept> = spec.keep_output.then(Kept::default);
    let out = child.stdout.take().map(|string| {
        let to: Option<Box<dyn Write + Send>> = if spec.silent {
            None
        } else {
            Some(Box::new(io::stdout()))
        };
        tee(
            string,
            Arc::clone(&tail),
            keep.clone(),
            limits.keep_bytes,
            to,
        )
    });
    let err = child.stderr.take().map(|string| {
        let to: Option<Box<dyn Write + Send>> = if spec.silent {
            None
        } else {
            Some(Box::new(io::stderr()))
        };
        tee(
            string,
            Arc::clone(&tail),
            keep.clone(),
            limits.keep_bytes,
            to,
        )
    });

    let meter = metered(spec, scoped.is_some());
    let started = clock();
    let mut watch = Watchdog {
        sample: None,
        sampled_ms: started,
        started_ms: started,
    };
    let mut verdict = None;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        verdict = advance(
            &mut watch,
            clock(),
            limits.timeout_seconds,
            limits.stall_seconds,
            || run_cpu_ms(group, spec.compiles),
        );
        if verdict.is_some() {
            kill_group(group, limits.kill_grace_ms);
            break child.wait()?;
        }
        pause(TICK_MS);
    };
    let gpu_ms = meter.and_then(Meter::finish);
    let scope = spec.usage_report.as_deref().and_then(cgroup::take_scope);
    if let (Some(_), Some(scope)) = (&verdict, &scope) {
        scope.kill();
    }
    [out, err].into_iter().for_each(settle);

    let tail = tail
        .lock()
        .map_or_else(|_| String::new(), |item| item.tail());
    let output = keep.and_then(|key| {
        key.lock()
            .ok()
            .map(|right| String::from_utf8_lossy(&right).into_owned())
    });
    let usage = measured(spec, gpu_ms);
    Ok(match verdict {
        Some(value) => Finished {
            code: exit_for(value.reason),
            stopped: Some(value.reason),
            stop_message: Some(value.message),
            tail,
            output,
            usage,
            scope,
        },
        None => Finished {
            code: exit_code_of(status),
            stopped: None,
            stop_message: None,
            tail,
            output,
            usage,
            scope,
        },
    })
}

/// Where a ticket's run reports its usage and scope, beside the queue folder.
#[must_use]
pub fn usage_report_path(queue_dir: &Path, item: &Ticket) -> PathBuf {
    queue_dir
        .with_file_name("check-usage")
        .join(file_name(item))
}

/// `SIGKILL` a run whose owner cannot: its group, then what left the group but not the scope.
fn kill_run(item: &Ticket, dir: &Path, run: i64) {
    signal_group(run, Signal::KILL);
    if let Some(scope) = cgroup::take_scope(&usage_report_path(dir, item)) {
        scope.kill();
    }
}

/// Stop a queued or running check.
///
/// Its owner kills the command's group (KILL after the grace period), records the run as killed and
/// drops the ticket; with no owner left, the group is killed and the ticket dropped here.
pub fn stop_ticket(item: &Ticket, dir: &Path) {
    if let Some(owner) = group_pid(item.pid)
        && kill_process(owner, Signal::TERM).is_ok()
    {
        return;
    }
    if let Some(run) = item.run_pid {
        kill_run(item, dir, run);
    }
    drop(fs::remove_file(dir.join(file_name(item))));
}

/// What a reap says before it kills the group a dead holder left.
#[must_use]
pub fn reap_message(item: &Ticket) -> String {
    format!(
        "overbridge check: the holder from {} died. Killing what it left running: {}",
        item.ws, item.command
    )
}

/// A workspace's check would not die after `SIGKILL`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("could not stop {alive} for {ws}. Kill it, then retry")]
pub struct StopError {
    /// The workspace whose checks were being stopped.
    pub ws: String,
    /// Each surviving command, as `repo: command (process group N)`, joined by `; `.
    pub alive: String,
}

/// A dead owner's ticket: kill the command it left running, so the queue moves on, then drop the ticket.
pub fn reap(item: &Ticket, dir: &Path, log: &mut dyn FnMut(&str)) {
    if let Some(run) = item.run_pid {
        if group_alive(run) {
            log(&reap_message(item));
        }
        kill_run(item, dir, run);
    }
    drop(fs::remove_file(dir.join(file_name(item))));
}

fn stopped(item: &Ticket, dir: &Path) -> bool {
    !dir.join(file_name(item)).exists() && item.run_pid.is_none_or(|run| !group_alive(run))
}

/// Stop every check `ws` has queued or running (see `stop_ticket`) and return once each one's command is gone.
///
/// A caller can then remove the files it was using. Gives owners `kill_grace_ms + 5 s` to stop their run. Returns how many tickets it stopped.
///
/// # Errors
///
/// Returns a `StopError` naming the commands whose process group would not die.
pub fn stop_checks_for(
    ws: &str,
    dir: &Path,
    kill_grace_ms: u64,
    before_ms: i64,
) -> Result<usize, StopError> {
    let mine: Vec<Ticket> = read_tickets(dir, &QueueOverrides::new())
        .into_iter()
        .filter(|item| item.ws == ws && item.queued_at_ms < before_ms)
        .collect();
    for item in &mine {
        stop_ticket(item, dir);
    }
    let wait_until = |ms: u64, poll: u64, all: &dyn Fn() -> bool| {
        let deadline = deadline_after(ms);
        while !all() && Instant::now() < deadline {
            pause(poll);
        }
    };
    wait_until(kill_grace_ms.saturating_add(5_000), 200, &|| {
        mine.iter().all(|item| stopped(item, dir))
    });

    let late: Vec<&Ticket> = mine.iter().filter(|item| !stopped(item, dir)).collect();
    for item in &late {
        if let Some(run) = item.run_pid {
            kill_run(item, dir, run);
        }
        drop(fs::remove_file(dir.join(file_name(item))));
    }
    wait_until(KILL_WAIT_MS, 100, &|| {
        late.iter().all(|item| stopped(item, dir))
    });

    let alive: Vec<String> = late
        .iter()
        .filter(|item| !stopped(item, dir))
        .map(|item| {
            format!(
                "{}: {} (process group {})",
                item.repo,
                item.command,
                item.run_pid.unwrap_or_default()
            )
        })
        .collect();
    if alive.is_empty() {
        Ok(mine.len())
    } else {
        Err(StopError {
            ws: ws.to_owned(),
            alive: alive.join("; "),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn sh(script: &str) -> Launch {
        Launch {
            cmd: vec!["sh".into(), "-c".into(), script.into()],
            capture: true,
            silent: true,
            ..Launch::default()
        }
    }

    const ROOMY: Limits = Limits {
        timeout_seconds: 600,
        stall_seconds: 600,
        kill_grace_ms: 100,
        tail_lines: 40,
        tail_chars: 4_000,
        keep_bytes: 4_000_000,
    };

    fn run(spec: &Launch, limits: Limits) -> (Finished, u32) {
        let mut pid = 0;
        let result = supervise(spec, limits, |pred| pid = pred, &system_clock_ms).expect("spawn");
        (result, pid)
    }

    #[rstest]
    #[case("exit 0", 0)]
    #[case("exit 3", 3)]
    #[case("exit 255", 255)]
    #[case("kill -9 $$", 137)]
    #[case("kill -TERM $$", 143)]
    fn exit_code_passes_through(#[case] script: &str, #[case] expected: i32) {
        let (res, _) = run(&sh(script), ROOMY);
        assert_eq!((res.code, res.stopped), (expected, None));
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        let spec = Launch {
            cmd: vec!["/nonexistent/overbridge-test".into()],
            ..Launch::default()
        };
        supervise(&spec, ROOMY, |_| (), &system_clock_ms).unwrap_err();
        supervise(&Launch::default(), ROOMY, |_| (), &system_clock_ms).unwrap_err();
    }

    #[test]
    fn capture_keeps_the_last_lines_of_stdout_and_stderr() {
        let (res, _) = run(&sh("seq 1 100; echo oops >&2"), ROOMY);
        let lines: Vec<String> = res.tail.lines().map(str::to_owned).collect();
        assert_eq!(lines.len(), 40);
        assert!(lines.contains(&"100".to_owned()));
        assert!(!lines.contains(&"60".to_owned()));
    }

    /// Stdout and stderr have a reader thread each, so their order in the tail is not fixed: assert on both being there.
    #[test]
    fn capture_keeps_stdout_and_stderr_together() {
        let (res, _) = run(&sh("echo out; echo oops >&2"), ROOMY);
        let mut lines: Vec<&str> = res.tail.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, ["oops", "out"]);
    }

    #[test]
    fn stdout_goes_to_the_file_when_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("out.txt");
        let spec = Launch {
            stdout_file: Some(file.clone()),
            ..sh("echo hi; echo err >&2")
        };
        let (res, _) = run(&spec, ROOMY);
        assert_eq!(fs::read_to_string(file).expect("file"), "hi\n");
        assert_eq!(res.tail, "err");
    }

    #[test]
    fn cwd_and_env_reach_the_command() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = Launch {
            cwd: Some(dir.path().to_path_buf()),
            env: vec![("OB_RUN_TEST".into(), "yes".into())],
            ..sh("echo $OB_RUN_TEST; pwd -P")
        };
        let (res, _) = run(&spec, ROOMY);
        let real = fs::canonicalize(dir.path()).expect("canonical");
        assert_eq!(res.tail, format!("yes\n{}", real.display()));
    }

    fn measured(script: &str, report: &Path) -> Launch {
        Launch {
            usage_report: Some(report.to_path_buf()),
            ..sh(script)
        }
    }

    fn has_scope(report: &Path) -> bool {
        cgroup::scoped(&["true".to_owned()], report).is_some()
    }

    #[test]
    fn a_run_without_a_scope_runs_as_before_and_has_no_usage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("no-such-dir/usage");
        let (res, _) = run(&measured("echo ran; exit 3", &report), ROOMY);
        assert_eq!((res.code, res.tail.as_str(), res.usage), (3, "ran", None));
    }

    #[test]
    fn a_scoped_run_reports_the_peak_of_its_whole_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("usage");
        if !has_scope(&report) {
            return;
        }
        let script = "head -c 100000000 /dev/zero | tail | wc -c; echo '$HOME'; exit 3";
        let (res, _) = run(&measured(script, &report), ROOMY);
        assert_eq!((res.code, res.tail.as_str()), (3, "100000000\n$HOME"));
        let usage = res.usage.expect("usage");
        assert!(usage.peak_bytes >= 90_000_000, "{usage:?}");
        assert!(usage.cpu_ms > 0, "{usage:?}");
        assert!(!report.exists());
    }

    #[test]
    fn a_scoped_run_keeps_the_command_environment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("usage");
        if !has_scope(&report) {
            return;
        }
        let spec = Launch {
            env: vec![("out".into(), "kept".into()), ("a//b".into(), "odd".into())],
            cmd: vec!["printenv".into(), "out".into(), "a//b".into()],
            ..measured("", &report)
        };
        let (res, _) = run(&spec, ROOMY);
        assert_eq!(res.tail, "kept\nodd");
        assert!(res.usage.is_some());
    }

    #[test]
    fn a_measured_missing_program_is_still_a_spawn_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = Launch {
            cmd: vec!["overbridge-no-such-program".into()],
            usage_report: Some(dir.path().join("usage")),
            ..Launch::default()
        };
        supervise(&spec, ROOMY, |_| (), &system_clock_ms).unwrap_err();
    }

    #[test]
    fn a_timed_out_scoped_run_kills_its_whole_tree_and_keeps_its_usage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("usage");
        // the TERM that stops a run also ends macOS `time`, before it reports
        if !cfg!(target_os = "linux") || !has_scope(&report) {
            return;
        }
        let limits = Limits {
            timeout_seconds: 1,
            ..ROOMY
        };
        let (res, pid) = run(&measured("sleep 30 & sleep 30", &report), limits);
        assert_eq!(res.code, 124);
        assert!(res.usage.is_some());
        assert!(!group_alive(i64::from(pid)));
    }

    /// Gone, or a zombie that only waits to be read.
    fn ended(pid: &str) -> bool {
        fs::read_to_string(format!("/proc/{}/stat", pid.trim())).map_or(true, |stat| {
            stat.rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim_start().starts_with('Z'))
        })
    }

    #[rstest]
    #[case::timeout(3, 600, 124)]
    #[case::stall(600, 1, 137)]
    fn a_stopped_scoped_run_kills_a_child_that_left_its_group(
        #[case] timeout_seconds: u64,
        #[case] stall_seconds: u64,
        #[case] expected: i32,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let report = dir.path().join("usage");
        if !has_scope(&report) {
            return;
        }
        let pidfile = dir.path().join("pid");
        let script = format!(
            "setsid sleep 30 >/dev/null 2>&1 & echo $! > {}; sleep 30",
            pidfile.display()
        );
        let limits = Limits {
            timeout_seconds,
            stall_seconds,
            ..ROOMY
        };
        let (res, _) = run(&measured(&script, &report), limits);
        assert_eq!(res.code, expected);
        let pid = fs::read_to_string(pidfile).expect("pid");
        let deadline = deadline_after(5_000);
        while !ended(&pid) && Instant::now() < deadline {
            pause(POLL_MS);
        }
        assert!(ended(&pid), "setsid child {pid} survived");
    }

    #[test]
    fn a_run_over_its_timeout_exits_124() {
        let limits = Limits {
            timeout_seconds: 1,
            ..ROOMY
        };
        let (res, pid) = run(&sh("sleep 30"), limits);
        assert_eq!((res.code, res.stopped), (124, Some(StopReason::TimedOut)));
        assert!(
            res.stop_message
                .is_some_and(|msg| msg.starts_with("stopped after 1s"))
        );
        assert!(!group_alive(i64::from(pid)));
    }

    #[test]
    fn a_run_using_no_cpu_exits_137() {
        let limits = Limits {
            stall_seconds: 1,
            ..ROOMY
        };
        let (res, pid) = run(&sh("sleep 30"), limits);
        assert_eq!((res.code, res.stopped), (137, Some(StopReason::Stalled)));
        assert_eq!(
            res.stop_message.as_deref(),
            Some("killed: it used no CPU for 1s (stall-seconds)")
        );
        assert!(!group_alive(i64::from(pid)));
    }

    #[test]
    fn a_busy_run_is_not_a_stall() {
        let limits = Limits {
            stall_seconds: 1,
            ..ROOMY
        };
        let (res, _) = run(
            &sh("i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done"),
            limits,
        );
        assert_eq!((res.code, res.stopped), (0, None));
    }

    #[test]
    fn a_child_that_ignores_term_is_killed_after_the_grace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let seen = dir.path().join("term-seen");
        let script = format!(
            "trap 'touch {}' TERM; while :; do sleep 0.05; done",
            seen.display()
        );
        let limits = Limits {
            timeout_seconds: 1,
            kill_grace_ms: 300,
            ..ROOMY
        };
        let (res, pid) = run(&sh(&script), limits);
        assert_eq!((res.code, res.stopped), (124, Some(StopReason::TimedOut)));
        assert!(seen.exists(), "TERM came first");
        assert!(!group_alive(i64::from(pid)), "KILL ended what TERM did not");
    }

    #[test]
    fn the_group_kill_takes_the_grandchildren() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pidfile = dir.path().join("grandchild");
        let script = format!("sleep 30 & echo $! > {}; wait", pidfile.display());
        let limits = Limits {
            timeout_seconds: 1,
            ..ROOMY
        };
        let (res, pid) = run(&sh(&script), limits);
        let grandchild: i64 = fs::read_to_string(pidfile)
            .expect("grandchild pid")
            .trim()
            .parse()
            .expect("number");
        assert_eq!(res.code, 124);
        assert_ne!(grandchild, i64::from(pid));
        assert!(!group_alive(i64::from(pid)));
        assert!(
            !Path::new(&format!("/proc/{grandchild}/stat")).exists() || {
                let stat =
                    fs::read_to_string(format!("/proc/{grandchild}/stat")).unwrap_or_default();
                stat.rsplit(')')
                    .next()
                    .is_some_and(|res| res.trim_start().starts_with('Z'))
            }
        );
    }

    #[test]
    fn group_cpu_counts_the_whole_group() {
        let mut child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn");
        let pgid = i64::from(child.id());
        assert!(group_alive(pgid));
        assert!(group_cpu_ms(pgid) < 1_000);
        kill_group(pgid, 100);
        assert!(!group_alive(pgid));
        assert_eq!(child.wait().expect("wait").signal(), Some(15));
    }

    fn ticket(pid: i64, run_pid: Option<i64>) -> Ticket {
        Ticket {
            pid,
            ws: "ghost".into(),
            repo: "app".into(),
            command: "sleep 30".into(),
            queued_at_ms: 1,
            priority: None,
            rank: None,
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid,
            running_since_ms: run_pid.map(|_| 1),
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        }
    }

    fn write_ticket(dir: &Path, item: &Ticket) -> PathBuf {
        let path = dir.join(file_name(item));
        fs::write(&path, serde_json::to_string(item).expect("json")).expect("write");
        path
    }

    fn orphan() -> Child {
        Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn")
    }

    fn dead_owner() -> i64 {
        let mut gone = Command::new("true").spawn().expect("spawn");
        let pid = i64::from(gone.id());
        gone.wait().expect("wait");
        pid
    }

    #[test]
    fn stopping_a_live_owner_signals_it_and_keeps_the_ticket() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut owner = Command::new("sleep").arg("30").spawn().expect("spawn");
        let item = ticket(i64::from(owner.id()), None);
        let path = write_ticket(dir.path(), &item);
        stop_ticket(&item, dir.path());
        assert_eq!(owner.wait().expect("wait").signal(), Some(15));
        assert!(path.exists());
    }

    #[test]
    fn stopping_a_dead_owner_kills_its_run_and_drops_the_ticket() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut run = orphan();
        let item = ticket(dead_owner(), Some(i64::from(run.id())));
        let path = write_ticket(dir.path(), &item);
        stop_ticket(&item, dir.path());
        assert_eq!(run.wait().expect("wait").signal(), Some(9));
        assert!(!path.exists());
    }

    #[test]
    fn reaping_kills_what_a_dead_holder_left_and_says_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut run = orphan();
        let item = ticket(dead_owner(), Some(i64::from(run.id())));
        let path = write_ticket(dir.path(), &item);
        let mut said = Vec::new();
        reap(&item, dir.path(), &mut |msg| said.push(msg.to_owned()));
        assert_eq!(run.wait().expect("wait").signal(), Some(9));
        assert!(!path.exists());
        assert_eq!(
            said,
            vec![
                "overbridge check: the holder from ghost died. Killing what it left running: sleep 30"
                    .to_owned()
            ]
        );
    }

    #[test]
    fn reaping_a_dead_holder_kills_the_scope_it_left() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue = dir.path().join("check-queue");
        let left = dir.path().join("left.scope");
        for made in [&queue, &left, &dir.path().join("check-usage")] {
            fs::create_dir_all(made).expect("mkdir");
        }
        let mut run = orphan();
        let item = ticket(dead_owner(), Some(i64::from(run.id())));
        write_ticket(&queue, &item);
        let mut record = usage_report_path(&queue, &item).into_os_string();
        record.push(".scope");
        fs::write(record, format!("{}\n", left.display())).expect("write");

        reap(&item, &queue, &mut |_| ());

        run.wait().expect("wait");
        assert_eq!(
            fs::read_to_string(left.join("cgroup.kill")).expect("killed"),
            "1"
        );
    }

    #[test]
    fn reaping_a_queued_ticket_only_drops_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = ticket(dead_owner(), None);
        let path = write_ticket(dir.path(), &item);
        reap(&item, dir.path(), &mut |msg| panic!("unexpected log {msg}"));
        assert!(!path.exists());
    }

    #[test]
    fn stopping_a_workspace_clears_its_orphans_and_counts_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut run = orphan();
        let mine = ticket(dead_owner(), Some(i64::from(run.id())));
        let other = Ticket {
            ws: "other".into(),
            queued_at_ms: 2,
            ..ticket(dead_owner(), None)
        };
        write_ticket(dir.path(), &mine);
        let kept = write_ticket(dir.path(), &other);
        assert_eq!(stop_checks_for("ghost", dir.path(), 100, i64::MAX), Ok(1));
        assert_eq!(run.wait().expect("wait").signal(), Some(9));
        assert!(kept.exists());
    }

    #[rstest]
    #[case("00:00:01", Some(1_000))]
    #[case("1:02", Some(62_000))]
    #[case("01:02.50", Some(62_500))]
    #[case("2-03:04:05", Some(183_845_000))]
    #[case("75:30.25", Some(4_530_250))]
    #[case("1", None)]
    #[case("abc", None)]
    #[case("1:xx", None)]
    #[case("1:2:3:4", None)]
    fn cpu_time_formats(#[case] text: &str, #[case] expected: Option<u64>) {
        assert_eq!(parse_cpu_time(text), expected);
    }

    #[rstest]
    #[case("  42  S 00:00:01", Some(1_000))]
    #[case("42 Ss+ 1:02", Some(62_000))]
    #[case("42 Z 00:00:01", None)]
    #[case("43 S 00:00:01", None)]
    #[case("42 S", None)]
    #[case("42 S 00:00:01 extra", None)]
    fn group_lines(#[case] line: &str, #[case] expected: Option<u64>) {
        assert_eq!(parse_group_line(line, 42).map(|msg| msg.cpu_ms), expected);
    }

    #[test]
    fn proc_members_are_the_live_ones_of_the_group_with_their_cpu_time() {
        let root = tempfile::tempdir().unwrap();
        let stats = [
            (
                7,
                "7 (a b) c) S 1 123 123 0 -1 4194560 100 0 0 0 150 50 0 0 20",
            ),
            (8, "8 (x) Z 1 123 123 0 -1 4194560 100 0 0 0 150 50 0 0 20"),
            (9, "9 (x) S 1 124 124 0 -1 4194560 100 0 0 0 1 1 0 0 20"),
        ];

        for (pid, stat) in stats {
            fs::create_dir_all(root.path().join(pid.to_string())).unwrap();
            fs::write(root.path().join(format!("{pid}/stat")), stat).unwrap();
        }
        let found = members_from_proc(&ProcFs::new(root.path()), 123).unwrap();
        let cpu: Vec<u64> = found.iter().map(|member| member.cpu_ms).collect();

        assert_eq!(cpu, [2_000]);
        assert!(members_from_proc(&ProcFs::new(root.path().join("gone")), 123).is_none());
    }

    #[test]
    fn tail_holds_a_split_character_until_its_rest_arrives() {
        let mut item = TailBuffer::new(40, 4_000);
        let bytes = "caf\u{e9} \u{1f600}\n".as_bytes();
        for chunk in bytes.chunks(1) {
            item.push_bytes(chunk);
        }
        assert_eq!(item.tail(), "caf\u{e9} \u{1f600}");
    }

    #[rstest]
    #[case("a\r\nb\rc\n\n  \n", "a\nb\nc")]
    #[case("", "")]
    #[case("x\u{feff}\u{a0}", "x")]
    fn tail_normalises_line_ends(#[case] text: &str, #[case] expected: &str) {
        let mut item = TailBuffer::new(40, 4_000);
        item.push(text);
        assert_eq!(item.tail(), expected);
    }

    #[test]
    fn tail_is_capped_in_utf16_units() {
        let mut item = TailBuffer::new(40, 4_000);
        item.push(&"x".repeat(5_000));
        assert_eq!(item.tail(), "x".repeat(4_000));
        let mut item = TailBuffer::new(40, 4_000);
        item.push(&"\u{1f600}".repeat(3_000));
        assert_eq!(item.tail().encode_utf16().count(), 4_000);
    }

    #[test]
    fn tail_buffer_keeps_only_the_end() {
        let mut item = TailBuffer::new(40, 4_000);
        item.push(&"a".repeat(20_000));
        item.push("end");
        assert!(item.tail().ends_with("aend"));
        assert_eq!(item.text.encode_utf16().count(), 16_000);
    }
}
