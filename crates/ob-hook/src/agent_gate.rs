//! `overbridge agent-gate`: the `PreToolUse` hook on Claude's `Agent` tool.
//!
//! Holds a new subagent until fewer than `max-running` run across the machine and the CPU has room,
//! and refuses after `wait-seconds`. Running subagents are markers under `<meta>/agent/<ws>.sub/`,
//! an allowed start is a file in `<meta>/agent-gate/`, and an mkdir of `.lock` there serialises decisions.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ob_checkq::gate::effective_cpu_percent;
use serde_json::{Value, json};

use crate::env::Env;
use crate::run::drop_refused;
use crate::timing::{self, Timer};

/// An older subagent marker is a leak (session killed before `SubagentStop`), not a running agent.
const RUNNING_MAX_MS: u64 = 3_600_000;

/// A start this gate allowed counts until its `SubagentStart` writes the marker.
const RESERVE_MS: u64 = 15_000;
const UNGATED: &str = ".ungated-";
const DEFAULT_AGENT_TYPE: &str = "general-purpose";
const LOCK_STALE_MS: u64 = 10_000;
const POLL_MS: u64 = 2_000;

/// A wait this long gets a message when it ends.
const WAIT_NOTICE_MS: u64 = 3_000;

/// Whether a new subagent starts now, and if not, what holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Start,
    Slots,
    Cpu,
}

/// The root `agent-gate` settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub max_running: u32,
    pub max_cpu_percent: f64,
    pub wait_seconds: u64,
}

impl Settings {
    /// Read the `agentGate` block of the root layers' JSON.
    #[must_use]
    pub fn from_json(block: &Value) -> Self {
        let int =
            |key: &str, default: u64| block.get(key).and_then(Value::as_u64).unwrap_or(default);

        Self {
            enabled: block
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            max_running: u32::try_from(int("maxRunning", 6)).unwrap_or(u32::MAX),
            max_cpu_percent: block
                .get("maxCpuPercent")
                .and_then(Value::as_f64)
                .unwrap_or(85.0),
            wait_seconds: int("waitSeconds", 600),
        }
    }
}

/// What the verdict is made from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input {
    /// Subagents running across every workspace, from their markers.
    pub running: u32,
    /// Starts allowed in the last `RESERVE_MS` whose marker may not be written yet.
    pub reserved: u32,
    /// How busy every core was over the last sample; none when it could not be measured.
    pub cpu_percent: Option<f64>,
    pub cores: u32,
    pub settings: Settings,
}

/// Whether a new subagent starts now. An idle machine always starts one, since outside load can stay high for hours.
#[must_use]
pub fn verdict(input: &Input) -> Verdict {
    let active = input.running.saturating_add(input.reserved);

    if !input.settings.enabled || active == 0 {
        return Verdict::Start;
    }

    if active >= input.settings.max_running {
        return Verdict::Slots;
    }

    // each reserved start counts a core: it is too new to show in the sample
    let busy = input.cpu_percent.map(|cpu| {
        effective_cpu_percent(
            cpu,
            f64::from(input.reserved),
            f64::from(input.cores.max(1)),
        )
    });

    if busy.is_some_and(|busy_percent| busy_percent >= input.settings.max_cpu_percent) {
        Verdict::Cpu
    } else {
        Verdict::Start
    }
}

/// Whether the verdict can depend on the CPU: with the gate off or nothing running it always starts, and with every slot taken it never does.
#[must_use]
pub const fn needs_cpu(running: u32, reserved: u32, settings: &Settings) -> bool {
    let active = running.saturating_add(reserved);

    settings.enabled && active > 0 && active < settings.max_running
}

/// Why a subagent is still waiting, or was refused, in words Claude can act on.
#[must_use]
pub fn message(verdict: Verdict, input: &Input, waited_seconds: u64) -> String {
    let active = input.running.saturating_add(input.reserved);
    let why = if verdict == Verdict::Slots {
        format!(
            "{active} subagents already run across the workspaces (max {})",
            input.settings.max_running
        )
    } else {
        let cpu = input
            .cpu_percent
            .map_or_else(|| "unknown".to_owned(), |cpu| format!("{}%", cpu.round()));

        format!(
            "the CPU is {cpu} busy (max {}%)",
            input.settings.max_cpu_percent
        )
    };

    format!(
        "overbridge agent gate: waited {waited_seconds}s and {why}. Start fewer subagents at once, or retry this one after the others finish."
    )
}

/// What Claude shows the user when the gate held a subagent back and then let it start.
#[must_use]
pub fn wait_notice(waited_ms: u64) -> String {
    let seconds = waited_ms.saturating_add(500) / 1000;

    format!(
        "overbridge agent gate: this subagent waited {seconds}s for a free slot (every workspace's subagents share one limit), then started."
    )
}

/// `--wait-seconds <n>`: the wait the session's hook timeout allows; none when absent or not a positive number.
#[must_use]
pub fn wait_arg(args: &[String]) -> Option<u64> {
    let at = args.iter().position(|arg| arg == "--wait-seconds")?;

    args.get(at.saturating_add(1))?
        .parse()
        .ok()
        .filter(|seconds| *seconds > 0)
}

/// Whether the hook input comes from inside a subagent (it names the agent).
///
/// Such a call never waits: its parent holds a slot, and a parent waiting on a held child deadlocks once every slot is a parent.
#[must_use]
pub fn from_subagent(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .get("agent_id")
                .and_then(Value::as_str)
                .map(|id| !id.is_empty())
        })
        .unwrap_or(false)
}

/// What the gate touches outside the files: the clock, the wait, the CPU and the process id.
#[derive(Clone, Copy)]
pub struct Ports<'a> {
    /// Milliseconds since the epoch.
    pub now: &'a dyn Fn() -> u64,
    pub sleep: &'a dyn Fn(u64),
    /// How busy the CPU was over a short window; none when it cannot be told.
    pub cpu: &'a dyn Fn() -> Option<f64>,
    pub cores: u32,
    pub pid: u32,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Ports").finish_non_exhaustive()
    }
}

fn gate_dir(meta: &Path) -> PathBuf {
    meta.join("agent-gate")
}

fn age_ms(path: &Path, now: u64) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let at = u64::try_from(
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;

    Some(now.saturating_sub(at))
}

/// The ages in ms of the files in `dir` (not dot files).
fn file_ages(dir: &Path, now: u64) -> Vec<u64> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| age_ms(&entry.path(), now))
        .collect()
}

fn count(ages: impl Iterator<Item = u64>, younger_than: u64) -> u32 {
    u32::try_from(ages.filter(|age| *age < younger_than).count()).unwrap_or(u32::MAX)
}

/// Reservations still live: files in the gate folder younger than `RESERVE_MS`.
fn reserved_count(meta: &Path, now: u64) -> u32 {
    count(file_ages(&gate_dir(meta), now).into_iter(), RESERVE_MS)
}

/// Running subagents of every workspace, from the markers in `<meta>/agent/<ws>.sub/`.
#[must_use]
pub fn running_agents(meta: &Path, now: u64) -> u32 {
    let ages = fs::read_dir(meta.join("agent"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".sub"))
        .flat_map(|entry| file_ages(&entry.path(), now));

    count(ages, RUNNING_MAX_MS)
}

/// Remove the reservations older than `RESERVE_MS`: their subagent has written its own marker, or never started.
fn prune_reservations(meta: &Path, now: u64) {
    for entry in fs::read_dir(gate_dir(meta)).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let old = (!name.starts_with('.') || name.starts_with(UNGATED))
            && age_ms(&entry.path(), now).is_some_and(|age| age >= RESERVE_MS);

        if old {
            drop(fs::remove_file(entry.path()));
        }
    }
}

fn owner(ws: &str, agent_type: &str) -> String {
    format!("{ws}\n{agent_type}")
}

fn called_type(raw: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .pointer("/tool_input/subagent_type")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| DEFAULT_AGENT_TYPE.to_owned())
}

// a subagent's child skips the gate: this stops its start releasing a gated start's reservation
fn note_ungated(meta: &Path, owner: &str, pid: u32, now: u64) -> io::Result<()> {
    fs::create_dir_all(gate_dir(meta))?;
    fs::write(gate_dir(meta).join(format!("{UNGATED}{pid}-{now}")), owner)
}

pub fn release_start(meta: &Path, ws: &str, agent_type: &str) {
    let owner = owner(ws, agent_type);
    let mut matching: Vec<_> = fs::read_dir(gate_dir(meta))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| fs::read_to_string(entry.path()).is_ok_and(|text| text == owner))
        .map(|entry| {
            let gated = !entry.file_name().to_string_lossy().starts_with(UNGATED);
            let modified = entry.metadata().and_then(|data| data.modified()).ok();

            (gated, modified, entry.path())
        })
        .filter(|(_, modified, _)| {
            modified.is_some_and(|at| {
                at.elapsed()
                    .is_ok_and(|age| age.as_millis() < u128::from(RESERVE_MS))
            })
        })
        .collect();

    matching.sort();

    let _released = matching
        .iter()
        .any(|(_, _, path)| fs::remove_file(path).is_ok());
}

/// Holds the gate's lock; dropping it releases it.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

/// Take the gate's lock (an atomic mkdir), breaking one a crashed hook left. None while another hook holds it.
#[expect(
    clippy::create_dir,
    reason = "mkdir failing with AlreadyExists is the lock; create_dir_all would succeed"
)]
fn lock(meta: &Path, now: u64) -> io::Result<Option<Lock>> {
    let path = gate_dir(meta).join(".lock");

    fs::create_dir_all(gate_dir(meta))?;

    match fs::create_dir(&path) {
        Ok(()) => Ok(Some(Lock(path))),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if age_ms(&path, now).is_some_and(|age| age > LOCK_STALE_MS) {
                let aside = ob_fs::set_stale_aside(&path, |held| {
                    age_ms(held, now).is_some_and(|age| age > LOCK_STALE_MS)
                })?;
                drop(aside.map(fs::remove_dir_all));
            }

            Ok(None)
        }
        Err(err) => Err(err),
    }
}

enum Step {
    Start,
    Refuse(String),
    Wait,
    Sample,
}

/// What the loop knows before it decides: whether it sampled, the sample, and how long it has waited.
#[derive(Clone, Copy)]
struct Reading {
    sampled: bool,
    cpu_percent: Option<f64>,
    waited: u64,
}

/// One decision under the lock.
fn decide(
    meta: &Path,
    ports: &Ports<'_>,
    settings: Settings,
    owner: &str,
    reading: Reading,
) -> io::Result<Step> {
    let Reading {
        sampled,
        cpu_percent,
        waited,
    } = reading;
    let now = (ports.now)();

    prune_reservations(meta, now);

    // reservations before markers: a start released between the reads counts twice, never zero
    let reserved = reserved_count(meta, (ports.now)());
    let input = Input {
        running: running_agents(meta, (ports.now)()),
        reserved,
        cpu_percent,
        cores: ports.cores,
        settings,
    };

    // the count moved between the first read and the lock: sample, then decide again
    if !sampled && needs_cpu(input.running, input.reserved, &settings) {
        return Ok(Step::Sample);
    }

    let verdict = verdict(&input);

    if verdict == Verdict::Start {
        fs::write(
            gate_dir(meta).join(format!("{}-{}", ports.pid, (ports.now)())),
            owner,
        )?;

        return Ok(Step::Start);
    }

    Ok(if waited >= settings.wait_seconds {
        Step::Refuse(message(verdict, &input, waited))
    } else {
        Step::Wait
    })
}

/// Wait for room; gives the refusal to show Claude, or none once the subagent may start.
///
/// # Errors
/// A gate folder or reservation that cannot be written; the hook then lets the call start.
pub fn wait_for_gate(
    meta: &Path,
    settings: Settings,
    ports: &Ports<'_>,
    owner: &str,
) -> io::Result<Option<String>> {
    let start = (ports.now)();

    fs::create_dir_all(gate_dir(meta))?;

    // set once a locked decision needs a sample the lock-free count did not
    let mut sample_anyway = false;

    // ends on a start or after wait_seconds, whether or not the lock was free
    loop {
        // the lock-free count decides whether the CPU sample is worth taking: an idle machine starts at once
        let now = (ports.now)();
        let sampled = sample_anyway
            || needs_cpu(
                running_agents(meta, now),
                reserved_count(meta, now),
                &settings,
            );
        let cpu_percent = if sampled { (ports.cpu)() } else { None };
        let waited = ((ports.now)().saturating_sub(start).saturating_add(500)) / 1000;

        if let Some(guard) = lock(meta, (ports.now)())? {
            let step = decide(
                meta,
                ports,
                settings,
                owner,
                Reading {
                    sampled,
                    cpu_percent,
                    waited,
                },
            );

            drop(guard);

            match step? {
                Step::Start => return Ok(None),
                Step::Refuse(why) => return Ok(Some(why)),
                Step::Sample => {
                    sample_anyway = true;

                    continue;
                }
                Step::Wait => {}
            }
        } else if waited >= settings.wait_seconds {
            return Ok(Some(format!(
                "overbridge agent gate: waited {waited}s for the gate's lock ({}). Retry this subagent later.",
                gate_dir(meta).join(".lock").display()
            )));
        }

        (ports.sleep)(POLL_MS);
    }
}

/// What the hook process prints and exits with.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub code: u8,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

fn load_settings(env: &Env) -> Result<Settings, ob_config::ConfigError> {
    let layers = ob_config::load_root_layers(
        &env.root.join("config.yml"),
        crate::providers::PROVIDERS.vocabulary(),
    )?;

    Ok(Settings::from_json(&layers.to_json()["agentGate"]))
}

/// The hook: exit 2 with the reason refuses the `Agent` call; exit 0 lets it start. A gate that cannot run allows the call.
/// `stdin` is the hook input and `args` the command's arguments after `agent-gate`.
pub fn run_hook(
    env: &Env,
    args: &[String],
    stdin: &str,
    ports: &Ports<'_>,
    timer: &mut Timer,
) -> Outcome {
    timer.payload(Some("PreToolUse"), Some("Agent"));

    let owner = owner(env.ws().unwrap_or(""), &called_type(stdin));
    let (outcome, how) = if from_subagent(stdin) {
        // a subagent's own Agent call is ungated but still timed
        drop(note_ungated(&env.meta(), &owner, ports.pid, (ports.now)()));

        (
            Outcome {
                code: 0,
                stdout: None,
                stderr: None,
            },
            "ok",
        )
    } else {
        gate_call(env, args, &owner, ports, timer)
    };

    // the guard marked the call as open, and a refused one gets no event to end it
    if outcome.code == 2
        && let Ok(input) = serde_json::from_str::<Value>(stdin)
    {
        drop_refused(env, &input, (ports.now)());
    }

    if env.timing
        && let Some(ws) = env.ws()
    {
        timing::append(
            &env.meta(),
            ws,
            &timer.finish_as((ports.now)(), "agent-gate", how),
        );
    }

    outcome
}

fn gate_call(
    env: &Env,
    args: &[String],
    owner: &str,
    ports: &Ports<'_>,
    timer: &mut Timer,
) -> (Outcome, &'static str) {
    let skipped = |why: &str| {
        (
            Outcome {
                code: 0,
                stdout: None,
                stderr: Some(format!("overbridge agent gate: skipped ({why})")),
            },
            "error",
        )
    };
    let settings = match timer.run("config", || load_settings(env)) {
        Ok(text) => text,
        Err(why) => return skipped(&why.to_string()),
    };
    let allowed = wait_arg(args).unwrap_or(settings.wait_seconds);
    let settings = Settings {
        wait_seconds: settings.wait_seconds.min(allowed),
        ..settings
    };
    let began = (ports.now)();

    // only the sleeps are the queue's wait; the rest of the gate is its own cost
    let slept = Cell::new(0.0);
    let sleep = |ms| {
        let from = Instant::now();

        (ports.sleep)(ms);
        slept.set(from.elapsed().as_secs_f64().mul_add(1000.0, slept.get()));
    };
    let counted = Ports {
        sleep: &sleep,
        ..*ports
    };
    let gated = timer.run("gate", || {
        wait_for_gate(&env.meta(), settings, &counted, owner)
    });

    timer.carve("gate", "wait", slept.get());

    match gated {
        Err(why) => skipped(&why.to_string()),
        Ok(Some(refusal)) => (
            Outcome {
                code: 2,
                stdout: None,
                stderr: Some(refusal),
            },
            "block",
        ),
        Ok(None) => {
            let waited = (ports.now)().saturating_sub(began);

            (
                Outcome {
                    code: 0,
                    stdout: (waited >= WAIT_NOTICE_MS)
                        .then(|| json!({ "systemMessage": wait_notice(waited) }).to_string()),
                    stderr: None,
                },
                "ok",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::{Duration, SystemTime};

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn settings(max_running: u32, max_cpu: f64) -> Settings {
        Settings {
            enabled: true,
            max_running,
            max_cpu_percent: max_cpu,
            wait_seconds: 600,
        }
    }

    fn input(running: u32, reserved: u32, cpu: Option<f64>) -> Input {
        Input {
            running,
            reserved,
            cpu_percent: cpu,
            cores: 10,
            settings: settings(4, 80.0),
        }
    }

    #[test]
    fn the_verdict_follows_slots_then_cpu() {
        let start = Verdict::Start;

        assert_eq!(
            [
                verdict(&input(2, 0, Some(40.0))),
                verdict(&input(3, 1, Some(40.0))),
                verdict(&input(2, 0, Some(85.0))),
                verdict(&input(1, 1, Some(65.0))),
                verdict(&input(1, 1, Some(75.0))),
                verdict(&input(0, 0, Some(100.0))),
                verdict(&input(2, 0, None)),
            ],
            [
                start,
                Verdict::Slots,
                Verdict::Cpu,
                start,
                Verdict::Cpu,
                start,
                start
            ]
        );
        assert_eq!(
            verdict(&Input {
                settings: Settings {
                    enabled: false,
                    ..settings(4, 80.0)
                },
                ..input(99, 0, Some(100.0))
            }),
            start
        );
    }

    #[test]
    fn a_sample_is_needed_only_with_something_running_and_a_slot_free() {
        let on = settings(4, 80.0);

        assert_eq!(
            [
                needs_cpu(0, 0, &on),
                needs_cpu(
                    2,
                    0,
                    &Settings {
                        enabled: false,
                        ..on
                    }
                ),
                needs_cpu(3, 1, &on),
                needs_cpu(1, 1, &on),
            ],
            [false, false, false, true]
        );
    }

    #[test]
    fn the_message_says_what_held_the_start() {
        assert_eq!(
            message(Verdict::Slots, &input(4, 0, None), 600),
            "overbridge agent gate: waited 600s and 4 subagents already run across the workspaces (max 4). Start fewer subagents at once, or retry this one after the others finish."
        );
        assert!(
            message(Verdict::Cpu, &input(2, 0, Some(91.2)), 600)
                .contains("the CPU is 91% busy (max 80%)")
        );
        assert!(message(Verdict::Cpu, &input(2, 0, None), 5).contains("the CPU is unknown busy"));
    }

    #[test]
    fn the_wait_argument_and_the_subagent_check_read_the_input() {
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();

        assert_eq!(
            [
                wait_arg(&args(&["--wait-seconds", "600"])),
                wait_arg(&args(&["--wait-seconds", "x"])),
                wait_arg(&args(&["--wait-seconds", "0"])),
                wait_arg(&args(&[])),
            ],
            [Some(600), None, None, None]
        );
        assert_eq!(
            [
                from_subagent(r#"{"agent_id":"a1","tool_name":"Agent"}"#),
                from_subagent(r#"{"agent_id":"","tool_name":"Agent"}"#),
                from_subagent(r#"{"tool_name":"Agent"}"#),
                from_subagent("not json"),
            ],
            [true, false, false, false]
        );
        assert_eq!(
            Settings::from_json(
                &json!({"enabled": true, "maxRunning": 2, "maxCpuPercent": 70, "waitSeconds": 9})
            ),
            Settings {
                enabled: true,
                max_running: 2,
                max_cpu_percent: 70.0,
                wait_seconds: 9
            }
        );
    }

    fn touch(path: &Path, age_ms: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let file = File::create(path).unwrap();

        file.set_modified(
            SystemTime::now()
                .checked_sub(Duration::from_millis(age_ms))
                .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn running_agents_counts_fresh_markers_of_every_workspace_and_skips_leaked_ones() {
        let meta = tempfile::tempdir().unwrap();
        let agent = meta.path().join("agent");

        touch(&agent.join("a.sub/s1"), 0);
        touch(&agent.join("b.sub/s2"), 0);
        touch(&agent.join("b.sub/old"), 2 * 3_600_000);
        touch(&agent.join("a.json"), 0);
        touch(&agent.join("c.sub/.hidden"), 0);

        let now = u64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();

        assert_eq!(running_agents(meta.path(), now), 2);
    }

    struct Clock {
        ms: Cell<u64>,
        slept: Cell<u64>,
    }

    fn epoch_now() -> u64 {
        u64::try_from(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap()
    }

    /// Run the gate with a clock that moves only when it sleeps; the CPU reading is `cpu`.
    fn gate(meta: &Path, settings: Settings, cpu: Option<f64>) -> (Option<String>, u64) {
        let clock = Clock {
            ms: Cell::new(epoch_now()),
            slept: Cell::new(0),
        };
        let now = || clock.ms.get();
        let sleep = |ms: u64| {
            clock.ms.set(clock.ms.get().saturating_add(ms));
            clock.slept.set(clock.slept.get().saturating_add(ms));
        };
        let cpu_now = || cpu;
        let ports = Ports {
            now: &now,
            sleep: &sleep,
            cpu: &cpu_now,
            cores: 10,
            pid: 42,
        };
        let out = wait_for_gate(meta, settings, &ports, "ws1\ngeneral-purpose").unwrap();

        (out, clock.slept.get())
    }

    fn reservations(meta: &Path) -> usize {
        file_ages(&gate_dir(meta), epoch_now()).len()
    }

    #[test]
    fn an_idle_machine_starts_and_reserves_a_slot_and_the_next_start_is_refused_when_the_wait_is_over()
     {
        let meta = tempfile::tempdir().unwrap();
        let one = Settings {
            wait_seconds: 4,
            ..settings(1, 80.0)
        };

        assert_eq!(gate(meta.path(), one, None), (None, 0));
        assert_eq!(reservations(meta.path()), 1);

        let (refusal, slept) = gate(meta.path(), one, None);

        assert_eq!(
            refusal.as_deref(),
            Some(
                "overbridge agent gate: waited 4s and 1 subagents already run across the workspaces (max 1). Start fewer subagents at once, or retry this one after the others finish."
            )
        );
        assert_eq!(slept, 4_000, "it polls every 2 s until the wait is over");
        assert!(
            !gate_dir(meta.path()).join(".lock").exists(),
            "the lock is released"
        );
    }

    #[test]
    fn a_busy_cpu_holds_a_start_only_while_others_run() {
        let meta = tempfile::tempdir().unwrap();
        let settings = Settings {
            wait_seconds: 2,
            ..settings(4, 80.0)
        };

        touch(&meta.path().join("agent/a.sub/s1"), 0);

        assert_eq!(
            gate(meta.path(), settings, Some(95.0)).0.as_deref(),
            Some(
                "overbridge agent gate: waited 2s and the CPU is 95% busy (max 80%). Start fewer subagents at once, or retry this one after the others finish."
            )
        );
        assert_eq!(gate(meta.path(), settings, Some(20.0)).0, None);
    }

    #[test]
    fn a_held_lock_refuses_after_the_wait_and_a_stale_one_is_broken() {
        let meta = tempfile::tempdir().unwrap();
        let settings = Settings {
            wait_seconds: 2,
            ..settings(4, 80.0)
        };
        let lock_path = gate_dir(meta.path()).join(".lock");

        fs::create_dir_all(&lock_path).unwrap();

        let (refusal, _) = gate(meta.path(), settings, None);

        assert_eq!(
            refusal,
            Some(format!(
                "overbridge agent gate: waited 2s for the gate's lock ({}). Retry this subagent later.",
                lock_path.display()
            ))
        );

        // the clock moves 2 s per poll, so a lock 20 s old is stale by the second poll
        File::open(&lock_path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(20))
            .unwrap();

        assert_eq!(gate(meta.path(), settings, None).0, None);
    }

    #[test]
    fn a_refused_agent_call_is_not_left_open() {
        let root = tempfile::tempdir().unwrap();
        let env = Env::from_vars(
            &|key| match key {
                "OVERBRIDGE_ROOT" => Some(root.path().display().to_string()),
                "OVERBRIDGE_NAME" => Some("ws1".to_owned()),
                _ => None,
            },
            Path::new("/nonexistent"),
        );
        let marker = env.meta().join("agent/ws1.calls/t1");

        fs::write(root.path().join("config.yml"), "version: 1\n").unwrap();
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "{}").unwrap();
        // every default slot is taken
        for id in ["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8"] {
            touch(&env.meta().join("agent/other.sub").join(id), 0);
        }

        let clock = Cell::new(epoch_now());
        let outcome = run_hook(
            &env,
            &["--wait-seconds".to_owned(), "1".to_owned()],
            r#"{"tool_name":"Agent","tool_use_id":"t1"}"#,
            &Ports {
                now: &|| clock.get(),
                sleep: &|ms| clock.set(clock.get().saturating_add(ms)),
                cpu: &|| Some(100.0),
                cores: 10,
                pid: 42,
            },
            &mut Timer::start(),
        );

        assert_eq!(outcome.code, 2);
        assert!(!marker.exists(), "the refused call is unmarked");
    }

    const EXPLORE: &str = "ws1\nExplore";

    #[rstest::rstest]
    #[case::its_own(&[("1-1", EXPLORE, 2_000)], "Explore", &[])]
    #[case::oldest_first(&[("1-1", EXPLORE, 2_000), ("1-2", EXPLORE, 1_000)], "Explore", &["1-2"])]
    #[case::expired_is_passed_over(&[("1-1", EXPLORE, 20_000), ("1-2", EXPLORE, 1_000)], "Explore", &["1-1"])]
    #[case::other_type(&[("1-1", EXPLORE, 1_000)], "Plan", &["1-1"])]
    #[case::other_workspace(&[("1-1", "ws2\nExplore", 1_000)], "Explore", &["1-1"])]
    #[case::nested_start(&[("1-1", EXPLORE, 2_000), (".ungated-1-2", EXPLORE, 1_000)], "Explore", &["1-1"])]
    fn a_start_releases_only_what_it_left(
        #[case] files: &[(&str, &str, u64)],
        #[case] agent_type: &str,
        #[case] left: &[&str],
    ) {
        let meta = tempfile::tempdir().unwrap();

        fs::create_dir_all(gate_dir(meta.path())).unwrap();

        for &(name, text, age) in files {
            let path = gate_dir(meta.path()).join(name);

            fs::write(&path, text).unwrap();
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(
                    SystemTime::now()
                        .checked_sub(Duration::from_millis(age))
                        .unwrap(),
                )
                .unwrap();
        }

        release_start(meta.path(), "ws1", agent_type);

        let mut names: Vec<_> = fs::read_dir(gate_dir(meta.path()))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();

        names.sort();
        assert_eq!(names, left);
    }

    #[test]
    fn reservations_expire_after_fifteen_seconds() {
        let meta = tempfile::tempdir().unwrap();

        touch(&gate_dir(meta.path()).join("1-1"), 16_000);
        touch(&gate_dir(meta.path()).join("2-2"), 1_000);

        assert_eq!(reserved_count(meta.path(), epoch_now()), 1);

        prune_reservations(meta.path(), epoch_now());

        assert_eq!(reservations(meta.path()), 1);
    }
}
