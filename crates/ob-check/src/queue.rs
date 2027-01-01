//! The wait for a turn in the check queue and the pieces around it.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Instant;

use ob_checkq::estimate::{Estimate, eta_slots, eta_summary, queue_etas};
use ob_checkq::gate::{
    self, Gate, Machine, decide, effective_cpu_percent, heavy_skips_queue, heavy_slot_full,
    holds_heavy, memory_left, unsettled_load,
};
use ob_checkq::predict::Predictor;
use ob_checkq::run::{reap, system_clock_ms};
use ob_checkq::ticket::{
    QueueOverrides, Ticket, blockers_of, comparator_for, file_name, lane_busy, lane_running,
    read_overrides, read_tickets, split_queue,
};
use ob_proc::darwin;

/// How long the wait sleeps between two looks at the queue.
pub const TURN_POLL_MS: u64 = 1_000;

/// The poll of a ticket at or next to the head of the queue, so a freed turn is not left idle for a whole poll.
pub const NEXT_IN_LINE_POLL_MS: u64 = 200;

/// Below this many ms per core, a CPU reading spans a scheduler tick or two and reads as 0% or 100%.
pub const MIN_CPU_WINDOW_MS: f64 = 500.0;

/// The nap until the first CPU sample: just past `MIN_CPU_WINDOW_MS`, as the CPU counters move in 10 ms ticks.
pub const CPU_SAMPLE_NAP_MS: u64 = 550;

/// Milliseconds per `/proc/stat` tick, for the usual 100 ticks per second.
const MS_PER_TICK: f64 = 10.0;

/// Time as the wait sees it; tests drive it with a fake so no case sleeps.
pub trait Clock {
    fn now_ms(&self) -> i64;
    fn sleep_ms(&self, ms: u64);
}

/// The wall clock and a real sleep.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        system_clock_ms()
    }

    fn sleep_ms(&self, ms: u64) {
        ob_checkq::run::pause(ms);
    }
}

const BYTES_PER_MB: u64 = 1024 * 1024;

/// Every core's idle and total time so far, summed; two of them give the share the CPU was busy in between.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuTimes {
    pub idle_ms: f64,
    pub total_ms: f64,
}

/// What the wait reads off the machine.
pub trait Host {
    fn cores(&self) -> f64;
    /// The 1-minute load average.
    fn load1(&self) -> f64;
    fn cpu_times(&self) -> CpuTimes;
    fn memory_available_bytes(&self) -> Option<u64>;
    /// The pids among `pids` whose process is alive and not a zombie.
    fn pids_alive(&self, pids: &[i64]) -> HashSet<i64>;
}

/// The last macOS CPU reading: when it was taken, and the times it summed to.
static DARWIN_CPU: Mutex<Option<(Instant, CpuTimes)>> = Mutex::new(None);

/// macOS gives a CPU share, not running times: the times grow by that share of the time since `before`.
fn add_share(before: CpuTimes, elapsed_ms: f64, cores: f64, busy_percent: f64) -> CpuTimes {
    let total = elapsed_ms * cores;

    CpuTimes {
        idle_ms: total.mul_add(1.0 - busy_percent / 100.0, before.idle_ms),
        total_ms: before.total_ms + total,
    }
}

fn darwin_cpu_times(cores: f64) -> CpuTimes {
    let busy = darwin::cpu_percent(cores, &darwin::run);
    let mut last = DARWIN_CPU.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let zero = CpuTimes {
        idle_ms: 0.0,
        total_ms: 0.0,
    };
    let (then, before) = last.unwrap_or((now, zero));
    let Some(busy) = busy else {
        return before;
    };
    let times = add_share(
        before,
        now.duration_since(then).as_secs_f64() * 1_000.0,
        cores,
        busy,
    );
    *last = Some((now, times));

    times
}

/// The machine this process runs on, read from `/proc`, or by [`darwin`] on macOS.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemHost;

impl Host for SystemHost {
    fn cores(&self) -> f64 {
        thread::available_parallelism()
            .ok()
            .and_then(|num| u32::try_from(num.get()).ok())
            .map_or(1.0, f64::from)
    }

    fn load1(&self) -> f64 {
        if cfg!(target_os = "macos") {
            return darwin::load1(&darwin::run).unwrap_or(0.0);
        }
        fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|text| parse_loadavg(&text))
            .unwrap_or(0.0)
    }

    fn cpu_times(&self) -> CpuTimes {
        if cfg!(target_os = "macos") {
            return darwin_cpu_times(self.cores());
        }
        fs::read_to_string("/proc/stat").map_or(
            CpuTimes {
                idle_ms: 0.0,
                total_ms: 0.0,
            },
            |text| parse_cpu_times(&text),
        )
    }

    fn memory_available_bytes(&self) -> Option<u64> {
        if cfg!(target_os = "macos") {
            let kib = darwin::memory(&darwin::run)?.avail_kb;
            return format!("{:.0}", kib * 1024.0).parse().ok();
        }
        fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| parse_mem_available(&text))
    }

    fn pids_alive(&self, pids: &[i64]) -> HashSet<i64> {
        pids.iter()
            .copied()
            .filter(|pid| u32::try_from(*pid).is_ok_and(ob_fs::liveness::pid_alive))
            .collect()
    }
}

#[must_use]
pub fn parse_mem_available(text: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()
        .map(|kib| kib.saturating_mul(1024))
}

/// The first field of `/proc/loadavg`.
#[must_use]
pub fn parse_loadavg(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

/// The aggregate `cpu` line of `/proc/stat`: idle and total time as `os.cpus()` sums them (user, nice, sys, irq, idle).
pub fn parse_cpu_times(text: &str) -> CpuTimes {
    let fields: Vec<f64> = text
        .lines()
        .find(|line| line.split_whitespace().next() == Some("cpu"))
        .map_or_else(Vec::new, |line| {
            line.split_whitespace()
                .skip(1)
                .map(|value| value.parse().unwrap_or(0.0))
                .collect()
        });
    let at = |idx: usize| fields.get(idx).copied().unwrap_or(0.0);
    let idle = at(3);
    let total = at(0) + at(1) + at(2) + at(5) + idle;

    CpuTimes {
        idle_ms: idle * MS_PER_TICK,
        total_ms: total * MS_PER_TICK,
    }
}

/// How busy every core was, in percent, between two samples; none when they span under `min_window_ms` per core.
#[must_use]
pub fn cpu_busy_percent(
    prev: CpuTimes,
    next: CpuTimes,
    cores: f64,
    min_window_ms: f64,
) -> Option<f64> {
    let total = next.total_ms - prev.total_ms;

    (total > 0.0 && total / cores >= min_window_ms)
        .then(|| 100.0 * (1.0 - (next.idle_ms - prev.idle_ms) / total))
}

/// A reader of how busy the CPU was since its last reading; it keeps its baseline until a reading spans `min_window_ms`.
pub fn cpu_meter(
    cores: f64,
    mut sample: impl FnMut() -> CpuTimes,
    min_window_ms: f64,
) -> impl FnMut() -> Option<f64> {
    let mut baseline = sample();

    move || {
        let now = sample();
        let busy = cpu_busy_percent(baseline, now, cores, min_window_ms);

        if busy.is_some() {
            baseline = now;
        }

        busy
    }
}

/// Tickets whose owner is alive, in queue order, and the ones left by dead owners, with every owner looked up in one batch.
pub fn split_live(tickets: Vec<Ticket>, host: &dyn Host) -> (Vec<Ticket>, Vec<Ticket>) {
    let pids: Vec<i64> = tickets.iter().map(|task| task.pid).collect();
    let alive = host.pids_alive(&pids);

    split_queue(tickets, |pid| alive.contains(&pid))
}

/// Why a queued check had not started yet, per poll. Declared in the order the history record lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WaitCause {
    /// A ticket ahead had not started (queue order).
    Queue,
    /// A ticket ahead had not started, and one of those was a heavy ticket held by `heavy-max-parallel`.
    HeadOfLine,
    /// `max-parallel` runs were going.
    Parallel,
    /// This ticket is heavy and `heavy-max-parallel` heavy runs were going.
    Heavy,
    Load,
    Cpu,
    Memory,
    Overhead,
    Detached,
}

impl WaitCause {
    /// The key the history record uses.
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

/// Ms waited per cause, in the order of `WaitCause`; a cause with no wait is absent.
pub type WaitsMs = BTreeMap<WaitCause, i64>;

/// `a` plus `b`, cause by cause, dropping causes that sum to nothing.
#[must_use]
pub fn add_waits(left: &WaitsMs, second: &WaitsMs) -> WaitsMs {
    let mut sum = left.clone();

    for (cause, ms) in second {
        let slot = sum.entry(*cause).or_insert(0);

        *slot = slot.saturating_add(*ms);
    }

    sum.retain(|_, ms| *ms > 0);
    sum
}

#[must_use]
pub fn total_wait_ms(waits: &WaitsMs) -> i64 {
    waits.values().sum()
}

/// What held a ticket back at one poll: the gate, with queue order behind a heavy ticket the full
/// heavy slot holds told apart as head-of-line. None for `Gate::Start`.
#[must_use]
pub fn wait_cause_of(gate: Gate, ahead: &[&Ticket], slot_full: bool) -> Option<WaitCause> {
    match gate {
        Gate::Start => None,
        Gate::Lane => Some(WaitCause::Queue),
        Gate::Queue => Some(
            if slot_full
                && ahead
                    .iter()
                    .any(|task| task.is_heavy() && !task.is_running())
            {
                WaitCause::HeadOfLine
            } else {
                WaitCause::Queue
            },
        ),
        Gate::Parallel => Some(WaitCause::Parallel),
        Gate::Heavy => Some(WaitCause::Heavy),
        Gate::Load => Some(WaitCause::Load),
        Gate::Cpu => Some(WaitCause::Cpu),
        Gate::Memory => Some(WaitCause::Memory),
    }
}

/// What holds the first unstarted ticket ahead; none while it is about to start.
#[must_use]
pub fn head_cause(
    ahead: &[&Ticket],
    live: &[Ticket],
    settings: &gate::Settings,
    machine: &Machine,
    overrides: &QueueOverrides,
) -> Option<WaitCause> {
    let head = ahead.iter().find(|task| !task.is_running())?;

    let gate = decide(head, live, settings, machine, overrides);

    // the CPU gate holds until its first sample, which says nothing about the head
    if gate == Gate::Cpu && machine.cpu_percent.is_none() {
        return None;
    }

    wait_cause_of(gate, &[], false).filter(|cause| *cause != WaitCause::Queue)
}

/// How long to sleep before the next look.
#[must_use]
pub fn nap_ms(gate: Gate, cpu_sampled: bool, ahead: &[&Ticket]) -> u64 {
    match gate {
        Gate::Cpu if !cpu_sampled => CPU_SAMPLE_NAP_MS,
        // `decide` names a full slot only when everything ahead runs, so this ticket is the head
        Gate::Parallel | Gate::Heavy => NEXT_IN_LINE_POLL_MS,
        Gate::Queue if ahead.iter().filter(|task| !task.is_running()).count() == 1 => {
            NEXT_IN_LINE_POLL_MS
        }
        Gate::Start | Gate::Queue | Gate::Lane | Gate::Load | Gate::Cpu | Gate::Memory => {
            TURN_POLL_MS
        }
    }
}

/// The gap since the last poll, charged to the cause that poll saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub cause: WaitCause,
    /// What held the head ticket of a `Queue` wait.
    pub head: Option<WaitCause>,
    pub at_ms: i64,
}

/// Ms waited so far: by cause, and the `Queue` part again by what held the head.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waited {
    pub waits_ms: WaitsMs,
    pub head_ms: WaitsMs,
}

impl Waited {
    /// With the gap from `open` to `now_ms` added.
    #[must_use]
    pub fn charged(&self, open: Open, now_ms: i64) -> Self {
        let gap = now_ms.saturating_sub(open.at_ms);
        let add = |sum: &WaitsMs, cause| add_waits(sum, &WaitsMs::from([(cause, gap)]));

        Self {
            waits_ms: add(&self.waits_ms, open.cause),
            head_ms: open
                .head
                .map_or_else(|| self.head_ms.clone(), |head| add(&self.head_ms, head)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitOutcome {
    /// False when the deadline passed first.
    pub started: bool,
    /// The wait split by cause: each poll's gap goes to the cause seen at its start.
    pub waited: Waited,
}

/// What the wait needs to know about the queue and its limits.
#[derive(Debug, Clone, Copy)]
pub struct WaitConfig<'a> {
    pub dir: &'a Path,
    pub settings: &'a gate::Settings,
    /// `wait-seconds`, for the messages.
    pub wait_seconds: u64,
    pub deadline_ms: i64,
    /// Redacts commands, so the estimates are keyed by the redacted command.
    pub redact: fn(&str) -> String,
}

/// The clock and machine the wait reads.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub clock: &'a dyn Clock,
    pub host: &'a dyn Host,
}

impl fmt::Debug for Env<'_> {
    fn fmt(&self, func: &mut fmt::Formatter<'_>) -> fmt::Result {
        func.debug_struct("Env").finish_non_exhaustive()
    }
}

/// Whether a heavy check starts past the queue now, judged on the live tickets and the machine.
#[must_use]
pub fn heavy_skips_now(
    past: Option<Estimate>,
    me: &Ticket,
    dir: &Path,
    settings: &gate::Settings,
    env: &Env<'_>,
) -> bool {
    let (live, _dead) = split_live(read_tickets(dir, &read_overrides(dir)), env.host);
    let machine = Machine {
        load1: env.host.load1(),
        cores: env.host.cores(),
        cpu_percent: None,
        memory_available_bytes: env.host.memory_available_bytes(),
        now_ms: env.clock.now_ms(),
    };

    heavy_skips_queue(past, me, &live, settings, &machine)
}

#[must_use]
pub fn lane_taken(me: &Ticket, dir: &Path, env: &Env<'_>) -> bool {
    let (live, _dead) = split_live(read_tickets(dir, &read_overrides(dir)), env.host);

    lane_busy(me, &live)
}

/// Fixed-point formatting; a tie rounds up.
fn js_fixed(item: f64, digits: usize) -> String {
    let scale = 10_f64.powi(i32::try_from(digits).unwrap_or(0));
    let scaled = item * scale;

    if item >= 0.0 && (scaled.fract() - 0.5).abs() < f64::EPSILON {
        format!("{:.digits$}", (scaled.floor() + 1.0) / scale)
    } else {
        format!("{item:.digits$}")
    }
}

fn label(task: &Ticket) -> String {
    format!("{}/{}: {}", task.ws, task.repo, task.command)
}

/// `. Estimate: start in ~2m, run ~3m10s` from past runs under the load now, so the agent knows how long it waits.
fn eta_line(me: &Ticket, live: &[Ticket], cfg: &WaitConfig<'_>, now_ms: i64) -> String {
    let predictor = Predictor::read(cfg.dir.parent().unwrap_or(cfg.dir));
    let running_count = live.iter().filter(|task| task.is_running()).count();
    let slots = eta_slots(running_count, cfg.settings.max_parallel);
    let etas = queue_etas(live, &predictor, slots, now_ms, &cfg.redact);

    eta_summary(etas.get(&file_name(me)))
}

/// The machine's side of a wait, as the log words it.
struct Reason {
    running_now: String,
    over_machine: String,
}

/// What is running, and which machine limit holds the start back (the CPU's when that is the gate, else the load's).
fn reason_for(
    gate: Gate,
    me: &Ticket,
    live: &[Ticket],
    machine: &Machine,
    cfg: &WaitConfig<'_>,
) -> Reason {
    let Machine {
        load1,
        cores,
        cpu_percent,
        now_ms: now,
        ..
    } = *machine;
    let limit = cores * cfg.settings.max_load_percent / 100.0;
    let running: Vec<&Ticket> = live.iter().filter(|task| task.is_running()).collect();
    let running_now = if running.is_empty() {
        "Nothing running yet".to_owned()
    } else {
        let labels: Vec<String> = running.iter().map(|task| label(task)).collect();
        format!("Running: {}", labels.join("; "))
    };
    let unsettled = unsettled_load(&running, now, cfg.settings.load_settle_ms);
    let over_load = format!(
        "load {} is over {} ({}% of {} cores)",
        js_fixed(load1 + unsettled, 2),
        js_fixed(limit, 1),
        cfg.settings.max_load_percent,
        cores,
    );
    let busy = cpu_percent.map_or_else(
        || "CPU not sampled yet".to_owned(),
        |ch| {
            let effective = effective_cpu_percent(ch, unsettled, cores);
            format!("CPU {}% busy", (effective + 0.5).floor())
        },
    );
    let over_cpu = format!("{busy}, max-cpu-percent {}", cfg.settings.max_cpu_percent);

    let over_machine = match gate {
        Gate::Cpu => over_cpu,
        Gate::Memory => format!(
            "available memory less this check's recorded peak is {} MB, under heavy-memory-floor-mb {}",
            memory_left(me, &running, cfg.settings, machine).unwrap_or(0) / BYTES_PER_MB,
            cfg.settings.heavy_memory_floor_bytes / BYTES_PER_MB,
        ),
        Gate::Start | Gate::Queue | Gate::Lane | Gate::Parallel | Gate::Heavy | Gate::Load => {
            over_load
        }
    };

    Reason {
        running_now,
        over_machine,
    }
}

fn yield_lane(me: &mut Ticket, live: &[Ticket], now: i64, dir: &Path) {
    if lane_running(me, live) {
        me.requeued_at_ms = Some(now);
        drop(write_ticket(&dir.join(file_name(me)), me));
    }
}

/// Take up a priority its armada was given, or a stage its workspace reached, while `me` waited.
fn reprioritise(me: &mut Ticket, dir: &Path) {
    let (Some(held), Some(meta)) = (me.armada, dir.parent()) else {
        return;
    };
    let now = ob_fs::armada_priority::read(meta).of_workspace(&me.ws);

    let behind = me
        .behind
        .map(|_| ob_fs::closeness::of_workspace(meta, &me.ws));

    if now != held || behind != me.behind {
        me.armada = Some(now);
        me.behind = behind;
        drop(write_ticket(&dir.join(file_name(me)), me));
    }
}

/// Wait until `me` may start (see `decide`). `on_wait` gets the split so far after each poll, with
/// the interval now running, so a run stopped while queued can record it. Everything announced goes to `log`.
pub fn wait_for_start(
    me: &Ticket,
    cfg: &WaitConfig<'_>,
    env: &Env<'_>,
    log: &mut dyn FnMut(&str),
    on_wait: &mut dyn FnMut(&Waited, Option<Open>),
) -> WaitOutcome {
    let cores = env.host.cores();
    let mut read_cpu = cpu_meter(cores, || env.host.cpu_times(), MIN_CPU_WINDOW_MS);
    let mut announced: Option<(Gate, Vec<String>)> = None;
    let mut waited = Waited::default();
    let mut last: Option<Open> = None;
    // a poll shorter than the CPU window has no new reading, so the one before it stands
    let mut last_cpu = None;
    let mut me = me.clone();

    loop {
        let overrides = read_overrides(cfg.dir);
        let (live, dead) = split_live(read_tickets(cfg.dir, &overrides), env.host);

        for task in &dead {
            reap(task, cfg.dir, &mut *log);
        }

        let now = env.clock.now_ms();
        yield_lane(&mut me, &live, now, cfg.dir);
        reprioritise(&mut me, cfg.dir);
        let load1 = env.host.load1();
        let cpu_percent = read_cpu().or(last_cpu);
        last_cpu = cpu_percent;
        let machine = Machine {
            load1,
            cores,
            cpu_percent,
            memory_available_bytes: env.host.memory_available_bytes(),
            now_ms: now,
        };
        let slot_full = heavy_slot_full(&live, cfg.settings);
        let ahead = blockers_of(&me, &live, comparator_for(&live, &overrides), |task| {
            holds_heavy(task, &live, cfg.settings, &machine)
        });
        let gate = decide(&me, &live, cfg.settings, &machine, &overrides);

        if let Some(open) = last {
            waited = waited.charged(open, now);
            on_wait(&waited, None);
        }

        let Some(cause) = wait_cause_of(gate, &ahead, slot_full) else {
            return WaitOutcome {
                started: true,
                waited,
            };
        };

        let head = (cause == WaitCause::Queue)
            .then(|| head_cause(&ahead, &live, cfg.settings, &machine, &overrides))
            .flatten();
        let open = Open {
            cause,
            head,
            at_ms: now,
        };
        last = Some(open);
        on_wait(&waited, Some(open));

        let Reason {
            running_now,
            over_machine,
        } = reason_for(gate, &me, &live, &machine, cfg);
        let machine_gate = matches!(gate, Gate::Load | Gate::Cpu | Gate::Memory);

        if now >= cfg.deadline_ms {
            let wait_seconds = cfg.wait_seconds;
            log(&if machine_gate {
                format!(
                    "overbridge check: {over_machine} for {wait_seconds}s (wait-seconds). Giving up"
                )
            } else {
                format!(
                    "overbridge check: the queue was still busy after {wait_seconds}s (wait-seconds). {running_now}"
                )
            });

            return WaitOutcome {
                started: false,
                waited,
            };
        }

        let names: Vec<String> = ahead.iter().map(|task| file_name(task)).collect();
        let key = (gate, names);

        if announced.as_ref() != Some(&key) {
            let cap = match (gate, cfg.settings.max_parallel) {
                (Gate::Parallel, Some(max)) => format!(" (max-parallel {max})"),
                (Gate::Lane, _) => " (one compiling check per worktree at a time)".to_owned(),
                (Gate::Heavy, _) => format!(
                    " (heavy-max-parallel {}: another compile is running)",
                    cfg.settings.heavy_max_parallel
                ),
                _ => String::new(),
            };
            let eta = eta_line(&me, &live, cfg, now);
            log(&if machine_gate {
                format!("overbridge check: {over_machine}, waiting. {running_now}{eta}")
            } else {
                format!(
                    "overbridge check: waiting behind {} in the queue{cap}. {running_now}{eta}",
                    ahead.len()
                )
            });
            announced = Some(key);
        }

        let poll = i64::try_from(nap_ms(gate, cpu_percent.is_some(), &ahead)).unwrap_or(i64::MAX);
        let nap = cfg.deadline_ms.saturating_sub(now).clamp(0, poll);
        env.clock.sleep_ms(u64::try_from(nap).unwrap_or(0));
    }
}

/// Write `ticket` to `file` through a `.tmp` file and a rename, so a reader never sees half of it. The bytes are compact JSON plus a newline.
///
/// # Errors
///
/// Returns an I/O error when the ticket cannot be serialised or the temp file cannot be written and renamed.
pub fn write_ticket(file: &Path, ticket: &Ticket) -> io::Result<()> {
    let json = serde_json::to_string(ticket).map_err(io::Error::other)?;

    ob_fs::write_atomic(file, format!("{json}\n").as_bytes()).map_err(Into::into)
}

/// Drop the ticket's file; a missing file is fine.
pub fn leave(dir: &Path, ticket: &Ticket) {
    drop(fs::remove_file(dir.join(file_name(ticket))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_checkq::estimate::seed_estimates;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::{Cell, RefCell};
    use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
    use std::path::PathBuf;
    use std::process::Command;

    type AfterSleep<'a> = Box<dyn Fn(u32) + 'a>;

    struct FakeClock<'a> {
        now: Cell<i64>,
        sleeps: Cell<u32>,
        after_sleep: AfterSleep<'a>,
    }

    impl Clock for FakeClock<'_> {
        fn now_ms(&self) -> i64 {
            self.now.get()
        }

        fn sleep_ms(&self, ms: u64) {
            self.now.set(
                self.now
                    .get()
                    .saturating_add(i64::try_from(ms).unwrap_or(0)),
            );
            self.sleeps.set(self.sleeps.get().saturating_add(1));
            (self.after_sleep)(self.sleeps.get());
        }
    }

    struct FakeHost {
        load1: f64,
        dead: Vec<i64>,
        /// The CPU counters stand still for this many reads, then move by a full window.
        still_reads: Cell<u32>,
    }

    impl Host for FakeHost {
        fn cores(&self) -> f64 {
            8.0
        }

        fn load1(&self) -> f64 {
            self.load1
        }

        fn cpu_times(&self) -> CpuTimes {
            let left = self.still_reads.get();
            self.still_reads.set(left.saturating_sub(1));
            let moved = if left == 0 { 8_000.0 } else { 0.0 };
            CpuTimes {
                idle_ms: moved,
                total_ms: moved,
            }
        }

        fn memory_available_bytes(&self) -> Option<u64> {
            None
        }

        fn pids_alive(&self, pids: &[i64]) -> HashSet<i64> {
            pids.iter()
                .copied()
                .filter(|pred| !self.dead.contains(pred))
                .collect()
        }
    }

    const ME_PID: i64 = 100;

    fn settings(max_parallel: Option<usize>) -> gate::Settings {
        gate::Settings {
            max_load_percent: 80.0,
            max_cpu_percent: 101.0,
            max_parallel,
            heavy_max_parallel: 0,
            skip_queue_seconds: 0,
            load_settle_ms: 60_000,
            skip_min_runs: 3,
            heavy_skip_queue_seconds: 0,
            heavy_memory_floor_bytes: 0,
        }
    }

    fn ticket(pid: i64, queued_at_ms: i64, running_since: Option<i64>) -> Ticket {
        Ticket {
            pid,
            ws: "other".to_owned(),
            repo: "app".to_owned(),
            command: "build".to_owned(),
            queued_at_ms,
            priority: None,
            rank: Some(0),
            icon: None,
            heavy: None,
            peak_bytes: None,
            run_pid: running_since.map(|_| pid),
            running_since_ms: running_since,
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
            behind: None,
            kind: None,
        }
    }

    struct Queue {
        root: tempfile::TempDir,
        dir: PathBuf,
    }

    fn queue(tickets: &[&Ticket]) -> Queue {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("check-queue");
        fs::create_dir_all(&dir).expect("queue dir");
        for task in tickets {
            write_ticket(&dir.join(file_name(task)), task).expect("write ticket");
        }
        Queue { root, dir }
    }

    struct Run {
        outcome: WaitOutcome,
        logs: Vec<String>,
        now: i64,
    }

    fn host(load1: f64, dead: &[i64]) -> FakeHost {
        FakeHost {
            load1,
            dead: dead.to_vec(),
            still_reads: Cell::new(u32::MAX),
        }
    }

    fn run(
        query: &Queue,
        settings: &gate::Settings,
        host: &FakeHost,
        wait_seconds: u64,
        after_sleep: AfterSleep<'_>,
    ) -> Run {
        let me = ticket(ME_PID, 1_000, None);
        let clock = FakeClock {
            now: Cell::new(0),
            sleeps: Cell::new(0),
            after_sleep,
        };
        let cfg = WaitConfig {
            dir: &query.dir,
            settings,
            wait_seconds,
            deadline_ms: i64::try_from(wait_seconds)
                .unwrap_or(0)
                .saturating_mul(1_000),
            redact: str::to_owned,
        };
        let env = Env {
            clock: &clock,
            host,
        };
        let logs = RefCell::new(Vec::new());
        let outcome = wait_for_start(
            &me,
            &cfg,
            &env,
            &mut |msg| logs.borrow_mut().push(msg.to_owned()),
            &mut |_, _| (),
        );
        Run {
            outcome,
            logs: logs.into_inner(),
            now: clock.now.get(),
        }
    }

    fn me_in(query: &Queue) {
        let me = ticket(ME_PID, 1_000, None);
        write_ticket(&query.dir.join(file_name(&me)), &me).expect("write me");
    }

    fn waits(pairs: &[(WaitCause, i64)]) -> WaitsMs {
        pairs.iter().copied().collect()
    }

    #[test]
    fn starts_at_once_when_the_queue_is_empty() {
        let query = queue(&[]);
        me_in(&query);
        let result = run(
            &query,
            &settings(None),
            &host(0.0, &[]),
            60,
            Box::new(|_| ()),
        );
        assert_eq!(
            (result.outcome, result.logs, result.now),
            (
                WaitOutcome {
                    started: true,
                    waited: Waited::default()
                },
                Vec::<String>::new(),
                0
            )
        );
    }

    #[test]
    fn waits_behind_an_earlier_ticket_until_it_leaves() {
        let earlier = ticket(50, 500, None);
        let query = queue(&[&earlier]);
        me_in(&query);
        let gone = query.dir.join(file_name(&earlier));
        let result = run(
            &query,
            &settings(None),
            &host(0.0, &[]),
            60,
            Box::new(move |num| {
                if num == 2 {
                    drop(fs::remove_file(&gone));
                }
            }),
        );
        assert_eq!(
            (result.outcome, result.logs, result.now),
            (
                WaitOutcome {
                    started: true,
                    waited: queued(400, &[])
                },
                vec![
                    "overbridge check: waiting behind 1 in the queue. Nothing running yet"
                        .to_owned()
                ],
                400
            )
        );
    }

    #[test]
    fn a_contested_start_waits_one_cpu_sample_not_a_full_poll() {
        let holder = ticket(50, 500, Some(0));
        let query = queue(&[&holder]);
        me_in(&query);
        let mut settings = settings(None);
        settings.max_cpu_percent = 100.0;
        let mut host = host(0.0, &[]);
        // the baseline and the first poll's reading
        host.still_reads = Cell::new(2);
        let result = run(&query, &settings, &host, 60, Box::new(|_| ()));
        assert_eq!(
            (
                result.outcome.started,
                result.outcome.waited.waits_ms,
                result.now
            ),
            (true, waits(&[(WaitCause::Cpu, 550)]), 550)
        );
    }

    #[test]
    fn a_slot_freed_between_cpu_samples_is_taken_on_the_last_reading() {
        let staying = ticket(50, 500, Some(0));
        let leaving = ticket(60, 600, Some(0));
        let query = queue(&[&staying, &leaving]);
        me_in(&query);
        let mut settings = settings(Some(2));
        settings.max_cpu_percent = 100.0;
        let mut host = host(0.0, &[]);
        host.still_reads = Cell::new(2);
        let gone = query.dir.join(file_name(&leaving));
        let result = run(
            &query,
            &settings,
            &host,
            60,
            Box::new(move |num| {
                if num == 2 {
                    drop(fs::remove_file(&gone));
                }
            }),
        );
        assert_eq!(
            (result.outcome.waited.waits_ms, result.now),
            (waits(&[(WaitCause::Parallel, 400)]), 400)
        );
    }

    #[rstest]
    #[case::no_cpu_sample_yet(Gate::Cpu, false, &[], 550)]
    #[case::busy_cpu(Gate::Cpu, true, &[], 1_000)]
    #[case::next_in_line(Gate::Queue, true, &[None, Some(0)], 200)]
    #[case::further_back(Gate::Queue, true, &[None, None], 1_000)]
    #[case::slots_full(Gate::Parallel, true, &[Some(0)], 200)]
    #[case::heavy_slot_full(Gate::Heavy, true, &[Some(0)], 200)]
    fn naps_by_what_holds_the_start(
        #[case] gate: Gate,
        #[case] cpu_sampled: bool,
        #[case] ahead: &[Option<i64>],
        #[case] expected: u64,
    ) {
        let tickets: Vec<Ticket> = ahead.iter().map(|since| ticket(50, 500, *since)).collect();
        let ahead: Vec<&Ticket> = tickets.iter().collect();
        assert_eq!(nap_ms(gate, cpu_sampled, &ahead), expected);
    }

    #[test]
    fn gives_up_after_wait_seconds_naming_what_runs() {
        let holder = ticket(50, 500, Some(500));
        let query = queue(&[&holder]);
        me_in(&query);
        let result = run(
            &query,
            &settings(Some(1)),
            &host(0.0, &[]),
            3,
            Box::new(|_| ()),
        );
        assert_eq!(
            (result.outcome, result.logs, result.now),
            (
                WaitOutcome {
                    started: false,
                    waited: Waited {
                        waits_ms: waits(&[(WaitCause::Parallel, 3_000)]),
                        head_ms: WaitsMs::new(),
                    }
                },
                vec![
                    "overbridge check: waiting behind 1 in the queue (max-parallel 1). Running: other/app: build".to_owned(),
                    "overbridge check: the queue was still busy after 3s (wait-seconds). Running: other/app: build".to_owned(),
                ],
                3_000
            )
        );
    }

    #[test]
    fn a_busy_machine_is_announced_then_given_up_on() {
        let holder = ticket(50, 500, Some(0));
        let query = queue(&[&holder]);
        me_in(&query);
        let result = run(
            &query,
            &settings(None),
            &host(8.0, &[]),
            1,
            Box::new(|_| ()),
        );
        assert_eq!(
            (result.outcome.started, result.logs),
            (
                false,
                vec![
                    "overbridge check: load 9.00 is over 6.4 (80% of 8 cores), waiting. Running: other/app: build".to_owned(),
                    "overbridge check: load 8.98 is over 6.4 (80% of 8 cores) for 1s (wait-seconds). Giving up".to_owned(),
                ]
            )
        );
    }

    #[test]
    fn the_announcement_carries_the_estimate() {
        let holder = ticket(50, 500, Some(0));
        let query = queue(&[&holder]);
        me_in(&query);
        seed_estimates(
            query.root.path(),
            &[("app".to_owned(), "build".to_owned(), 10_000)],
            20,
        );
        let result = run(
            &query,
            &settings(Some(1)),
            &host(0.0, &[]),
            1,
            Box::new(|_| ()),
        );
        assert_eq!(
            result.logs.first().map(String::as_str),
            Some(
                "overbridge check: waiting behind 1 in the queue (max-parallel 1). Running: other/app: build. Estimate: start in ~10s, run ~10s"
            )
        );
    }

    #[test]
    fn reaps_a_dead_holder_kills_its_run_and_starts() {
        let mut orphan = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn");
        let mut dead = ticket(50, 500, Some(500));
        dead.run_pid = Some(i64::from(orphan.id()));
        dead.ws = "ghost".to_owned();
        dead.command = "sleep 30".to_owned();
        let query = queue(&[&dead]);
        me_in(&query);
        let result = run(
            &query,
            &settings(None),
            &host(0.0, &[50]),
            60,
            Box::new(|_| ()),
        );
        assert_eq!(orphan.wait().expect("wait").signal(), Some(9));
        assert_eq!(
            (result.outcome.started, result.logs, query.dir.join(file_name(&dead)).exists()),
            (
                true,
                vec!["overbridge check: the holder from ghost died. Killing what it left running: sleep 30".to_owned()],
                false
            )
        );
    }

    fn queued(ms: i64, head: &[(WaitCause, i64)]) -> Waited {
        Waited {
            waits_ms: waits(&[(WaitCause::Queue, ms)]),
            head_ms: waits(head),
        }
    }

    #[test]
    fn a_queue_wait_records_what_holds_the_head() {
        let running = ticket(50, 400, Some(0));
        let head = ticket(60, 500, None);
        let query = queue(&[&running, &head]);
        me_in(&query);
        let gone = query.dir.join(file_name(&head));
        let result = run(
            &query,
            &settings(Some(1)),
            &host(0.0, &[]),
            60,
            Box::new(move |num| {
                if num == 2 {
                    drop(fs::remove_file(&gone));
                    drop(fs::remove_file(gone.with_file_name(file_name(&running))));
                }
            }),
        );

        assert_eq!(
            result.outcome.waited,
            queued(400, &[(WaitCause::Parallel, 400)])
        );
    }

    #[rstest]
    #[case::no_sample(None, None)]
    #[case::busy(Some(100.0), Some(WaitCause::Cpu))]
    fn the_head_is_charged_to_cpu_only_on_a_sample(
        #[case] cpu_percent: Option<f64>,
        #[case] expected: Option<WaitCause>,
    ) {
        let running = ticket(50, 400, Some(0));
        let head = ticket(60, 500, None);
        let live = [running, head];
        let machine = Machine {
            load1: 0.0,
            cores: 8.0,
            cpu_percent,
            memory_available_bytes: None,
            now_ms: 600_000,
        };

        let mut settings = settings(None);
        settings.max_cpu_percent = 80.0;

        assert_eq!(
            head_cause(
                &[&live[1]],
                &live,
                &settings,
                &machine,
                &QueueOverrides::new()
            ),
            expected
        );
    }

    #[rstest]
    #[case::queue(Gate::Queue, false, WaitCause::Queue)]
    #[case::queue_behind_held_heavy(Gate::Queue, true, WaitCause::HeadOfLine)]
    #[case::parallel(Gate::Parallel, false, WaitCause::Parallel)]
    #[case::heavy(Gate::Heavy, true, WaitCause::Heavy)]
    #[case::load(Gate::Load, false, WaitCause::Load)]
    #[case::cpu(Gate::Cpu, false, WaitCause::Cpu)]
    #[case::memory(Gate::Memory, false, WaitCause::Memory)]
    fn gate_to_cause(#[case] gate: Gate, #[case] slot_full: bool, #[case] expected: WaitCause) {
        let mut heavy = ticket(1, 1, None);
        heavy.heavy = Some(true);
        let ahead = [&heavy];
        assert_eq!(wait_cause_of(gate, &ahead, slot_full), Some(expected));
        assert_eq!(wait_cause_of(Gate::Start, &ahead, slot_full), None);
    }

    #[test]
    fn waits_add_up_per_cause_and_drop_zeros() {
        let sum = add_waits(
            &waits(&[(WaitCause::Queue, 5), (WaitCause::Load, 2)]),
            &waits(&[(WaitCause::Queue, 7), (WaitCause::Cpu, 0)]),
        );
        assert_eq!(sum, waits(&[(WaitCause::Queue, 12), (WaitCause::Load, 2)]));
        assert_eq!(total_wait_ms(&sum), 14);
    }

    #[rstest]
    #[case(
        "cpu  100 10 50 800 20 5 3 0 0 0\ncpu0 1 1 1 1 1 1 1 0 0 0\n",
        8_000.0,
        9_650.0
    )]
    #[case("intr 1 2 3\n", 0.0, 0.0)]
    #[case("", 0.0, 0.0)]
    fn proc_stat(#[case] text: &str, #[case] idle: f64, #[case] total: f64) {
        assert_eq!(
            parse_cpu_times(text),
            CpuTimes {
                idle_ms: idle,
                total_ms: total
            }
        );
    }

    #[rstest]
    #[case("0.52 0.58 0.59 1/467 12345\n", Some(0.52))]
    #[case("12.00 1 1 1/1 1", Some(12.0))]
    #[case("", None)]
    #[case("x 1 1", None)]
    fn loadavg(#[case] text: &str, #[case] expected: Option<f64>) {
        assert_eq!(parse_loadavg(text), expected);
    }

    #[test]
    fn available_memory_reads_in_bytes() {
        let text = "MemTotal:  16000 kB\nMemAvailable:    4000 kB\n";

        assert_eq!(parse_mem_available(text), Some(4_096_000));
        assert_eq!(parse_mem_available("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn the_cpu_meter_holds_its_baseline_until_a_window_is_long_enough() {
        let samples = RefCell::new(
            [
                (0.0, 0.0),
                (100.0, 200.0),
                (1_000.0, 4_000.0),
                (1_500.0, 6_000.0),
            ]
            .into_iter()
            .map(|(idle_ms, total_ms)| CpuTimes { idle_ms, total_ms })
            .collect::<Vec<_>>()
            .into_iter(),
        );
        let next = || samples.borrow_mut().next().expect("sample");
        let mut read = cpu_meter(2.0, next, MIN_CPU_WINDOW_MS);
        assert_eq!(read(), None, "200ms over 2 cores is under the window");
        assert_eq!(
            read(),
            Some(75.0),
            "idle 1000 of 4000 since the first baseline"
        );
        assert_eq!(read(), Some(75.0), "idle 500 of 2000 since the second");
    }

    #[rstest]
    #[case(6.25, 1, "6.3")]
    #[case(6.4, 1, "6.4")]
    #[case(9.0, 2, "9.00")]
    #[case(0.125, 2, "0.13")]
    fn to_fixed_rounds_ties_up(#[case] item: f64, #[case] digits: usize, #[case] expected: &str) {
        assert_eq!(js_fixed(item, digits), expected);
    }

    #[test]
    fn a_ticket_is_written_whole_and_left_cleanly() {
        let query = queue(&[]);
        let mut task = ticket(7, 1_700_000_000_123, Some(1_700_000_000_456));
        task.priority = Some("high".to_owned());
        let file = query.dir.join(file_name(&task));
        write_ticket(&file, &task).expect("write");
        assert_eq!(
            fs::read_to_string(&file).expect("read"),
            "{\"pid\":7,\"ws\":\"other\",\"repo\":\"app\",\"command\":\"build\",\"queuedAtMs\":1700000000123,\"priority\":\"high\",\"rank\":0,\"runPid\":7,\"runningSinceMs\":1700000000456}\n"
        );
        assert_eq!(fs::read_dir(&query.dir).expect("dir").count(), 1);
        leave(&query.dir, &task);
        leave(&query.dir, &task);
        assert_eq!(fs::read_dir(&query.dir).expect("dir").count(), 0);
    }

    #[test]
    fn a_cpu_share_reads_back_from_the_times_it_grew() {
        let before = CpuTimes {
            idle_ms: 100.0,
            total_ms: 200.0,
        };
        let after = add_share(before, 1_000.0, 4.0, 75.0);

        assert_eq!(cpu_busy_percent(before, after, 4.0, 500.0), Some(75.0));
    }
}
