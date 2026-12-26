//! The check wake before each watch tick: delivers finished queued check results to the agent,
//! stores an iceboxed agent's in its inbox and iceboxes one that only waits.
//!
//! The rules are `ob_checkq::wake_tick`; this is the order of reads and writes around them, over
//! injected ports.

use std::path::Path;

use ob_automation::{Log, Note};
use ob_checkq::wake::{self, Batch, Check, Outcome, Pending};
use ob_checkq::wake_tick::{
    self as rules, Facts, GIVE_UP_AFTER_MS, GIVE_UP_ATTEMPTS, Queued, REFUSED_RETRY_MAX_MS, Seat,
    Step,
};
use ob_fs::SystemPace;
use ob_fs::inbox::{self, Event};
use ob_inbox::{Raise, raise};
use ob_proto::agent::AgentState;
use ob_proto::state::TaskKind;
use ob_proto::state::{State, Workspace};
use ob_shellview::redact_command;
use ob_watch::is_resting;

/// The `check-wake` block of the root config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WakeConfig {
    pub enabled: bool,
    pub icebox_after_minutes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AgentView {
    pub turn: Turn,
    pub at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Unknown,
    Running,
    BackgroundOnly,
    Over,
}

impl Turn {
    pub(crate) const fn of(state: Option<&AgentState>) -> Self {
        match state {
            None => Self::Unknown,
            Some(AgentState::Bg) => Self::BackgroundOnly,
            _ if is_resting(state) => Self::Over,
            Some(_) => Self::Running,
        }
    }
}

/// The words that reach the log and the retry note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal(String);

impl From<String> for Refusal {
    fn from(words: String) -> Self {
        Self(words)
    }
}

impl Refusal {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub(crate) trait WakeWorld {
    /// A detached run of `check` for `ws` is alive.
    fn live(&self, ws: &str, check: &Check) -> bool;
    fn agent(&self, ws: &str) -> AgentView;
    /// The workspace's agent pane is open.
    fn pane_open(&self, ws: &str) -> bool;
    fn focused(&self) -> Option<String>;
    fn in_session(&self) -> bool;
}

pub(crate) trait WakeActs {
    /// Returns the path of the file.
    fn report(&mut self, ws: &str, batches: &[Batch]) -> Result<String, Refusal>;
    /// Opens the agent's tab when it has none; returns a line saying what was sent.
    fn deliver(&mut self, ws: &str, prompt: &str) -> Result<String, Refusal>;
    fn icebox(&mut self, ws: &str, next: &str) -> Result<(), Refusal>;
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WakeReport {
    pub delivered: Vec<String>,
    pub iceboxed: Vec<String>,
    pub logs: Vec<String>,
}

impl WakeReport {
    /// The workspaces just delivered to.
    pub(crate) fn woken(&self) -> Vec<String> {
        self.delivered.clone()
    }
}

pub(crate) struct Tick<'a> {
    /// Where the tick says what it did.
    pub log: &'a Log,
    pub meta: &'a Path,
    pub state: &'a State,
    pub config: WakeConfig,
    pub now_ms: i64,
    pub marker: &'a str,
    pub removing: &'a dyn Fn(&Workspace) -> bool,
}

fn pending_commands(file: &Pending) -> String {
    rules::pending_entries(file)
        .iter()
        .map(|entry| format!("{}: {}", entry.check.repo, entry.check.command))
        .collect::<Vec<_>>()
        .join("; ")
}

fn step_for(
    tick: &Tick<'_>,
    world: &dyn WakeWorld,
    ws: &str,
    record: &Workspace,
    file: &Pending,
) -> Step {
    let agent = world.agent(ws);
    let pane_open = record.iceboxed.is_none() && world.pane_open(ws);
    let now = tick.now_ms;

    rules::step(&Facts {
        queued: Queued {
            ready: !rules::ready_batches(file).is_empty(),
            pending: !rules::pending_entries(file).is_empty(),
        },
        seat: Seat {
            ordinary: record.review.is_none()
                && record.admin.is_none()
                && !ob_proc::tree::is_orchestration_tab(ws),
            focused: world.focused().as_deref() == Some(ws),
        },
        iceboxed: record.iceboxed.is_some(),
        agent_busy: pane_open && agent.turn == Turn::Running,
        resting_ms: agent
            .at_ms
            .filter(|_| agent.turn == Turn::Over)
            .map(|at| now.saturating_sub(at)),
        icebox_after_minutes: tick.config.icebox_after_minutes,
    })
}

/// A write that lost the lock is retried by the next tick.
fn quiet(done: bool) {
    if !done {
        tracing::debug!("check wake: a lock was busy; the next tick retries");
    }
}

fn patch(meta: &Path, ws: &str, id: &str, change: impl Fn(&mut Event)) -> bool {
    inbox::update(meta, ws, &SystemPace, |events| {
        events
            .into_iter()
            .map(|mut event| {
                if event.id == id {
                    change(&mut event);
                }
                event
            })
            .collect()
    })
}

fn event_of(ready: &[Batch], path: Option<&str>, now_ms: i64) -> Event {
    Event::check_result(
        rules::event_id(ready),
        u64::try_from(now_ms).unwrap_or_default(),
        rules::summary(ready),
        rules::report(ready),
        path.map(str::to_owned),
    )
}

fn without(meta: &Path, ws: &str, ready: &[Batch]) {
    quiet(wake::update(meta, ws, |file| {
        rules::without_delivered(file, ready)
    }));
}

/// The tasks the checks that ran and did not pass ask for.
fn failed_checks(ready: &[Batch]) -> Vec<Raise> {
    ready
        .iter()
        .flat_map(|batch| &batch.entries)
        .filter(|entry| {
            entry.result.as_ref().is_some_and(|result| {
                matches!(
                    result.outcome,
                    Outcome::Failed | Outcome::TimedOut | Outcome::Stalled
                )
            })
        })
        .map(|entry| {
            let command = redact_command(&entry.check.command);
            let repo = &entry.check.repo;

            Raise {
                source: format!("check:{repo}:{command}"),
                kind: TaskKind::Ci,
                title: format!("fix the failed check in {repo}: {command}"),
            }
        })
        .collect()
}

/// What one delivery is about.
struct Job<'a> {
    tick: &'a Tick<'a>,
    ws: &'a str,
    ready: &'a [Batch],
    id: String,
    /// The inbox alone takes the results: the agent pane is open, or the workspace is iceboxed.
    pane_open: bool,
}

fn deliver_results(
    job: &Job<'_>,
    acts: &mut dyn WakeActs,
    logs: &mut Vec<String>,
) -> Result<(), Refusal> {
    let Job {
        tick,
        ws,
        ready,
        id,
        pane_open,
    } = job;
    let path = acts.report(ws, ready);
    // tasks first, and once: a retry finds the event and leaves a task the agent resolved alone
    if !inbox::holds(tick.meta, ws, id)
        && let Err(why) = raise(tick.meta, ws, &failed_checks(ready), &SystemPace)
    {
        logs.push(format!("{ws}: tasks not written: {why}"));
    }
    let stored = inbox::update(tick.meta, ws, &SystemPace, |events| {
        let mut next = events;
        if !next.iter().any(|event| event.id == *id) {
            next.push(event_of(ready, path.as_deref().ok(), tick.now_ms));
        }
        next
    });

    if !stored {
        return Err(Refusal::from("the inbox is locked".to_owned()));
    }
    let path = path?;

    if *pane_open {
        return Ok(());
    }
    let prompt = rules::prompt(ready, &path, tick.marker);

    logs.push(acts.deliver(ws, &prompt)?);

    Ok(())
}

/// Back off on disk, or stop delivering for good; returns the refusal count.
fn note_refusal(job: &Job<'_>, known: Option<&Event>, cause: &str, logs: &mut Vec<String>) -> u64 {
    let Job {
        tick,
        ws,
        ready,
        id,
        ..
    } = job;
    let now = u64::try_from(tick.now_ms).unwrap_or_default();
    let attempts = known
        .and_then(|event| event.attempts)
        .unwrap_or(0)
        .saturating_add(1);
    let since = known.map_or(now, |event| event.at_ms);
    let gave_up = attempts >= GIVE_UP_ATTEMPTS || now.saturating_sub(since) >= GIVE_UP_AFTER_MS;
    let retry = now.saturating_add(REFUSED_RETRY_MAX_MS.min(rules::retry_gap_ms(attempts)));
    let stored = patch(tick.meta, ws, id, |event| {
        event.attempts = Some(attempts);
        if gave_up {
            event.gave_up_at_ms = Some(now);
        } else {
            event.retry_at_ms = Some(retry);
        }
    });

    let why = if gave_up {
        "gave up delivering check results, which wait in the inbox"
    } else {
        "could not deliver check results"
    };
    journal(tick, ws, Note::failed, &format!("{why}: {cause}"));

    if gave_up && stored {
        without(tick.meta, ws, ready);
        logs.push(format!(
            "check wake for {ws}: gave up delivering the results after {attempts} refusals ({cause}). They wait in its inbox"
        ));
    }

    attempts
}

fn deliver_ready(
    job: &Job<'_>,
    acts: &mut dyn WakeActs,
    report: &mut WakeReport,
) -> Result<(), Refusal> {
    let Job {
        tick,
        ws,
        ready,
        id,
        pane_open,
    } = job;
    let known = inbox::read(tick.meta, ws)
        .into_iter()
        .find(|event| event.id == *id);
    let now = u64::try_from(tick.now_ms).unwrap_or_default();

    if known
        .as_ref()
        .is_some_and(|event| event.gave_up_at_ms.is_some() || event.read_at_ms.is_some())
    {
        without(tick.meta, ws, ready);

        return Ok(());
    }
    if known
        .as_ref()
        .and_then(|event| event.retry_at_ms)
        .is_some_and(|at| now < at)
    {
        return Ok(());
    }
    if let Err(cause) = deliver_results(job, acts, &mut report.logs) {
        let attempts = note_refusal(job, known.as_ref(), cause.as_str(), &mut report.logs);

        return if attempts == 1 { Err(cause) } else { Ok(()) };
    }
    if !*pane_open {
        quiet(patch(tick.meta, ws, id, |event| {
            event.read_at_ms.get_or_insert(now);
        }));
    }
    without(tick.meta, ws, ready);
    journal(tick, ws, Note::done, "delivered check results");
    report.delivered.push((*ws).to_owned());

    Ok(())
}

type Kind<'a> = fn((&'static str, &'static str), &'a str) -> Note<'a>;

fn journal<'a>(tick: &Tick<'_>, ws: &'a str, kind: Kind<'a>, why: &'a str) {
    tick.log.note(&kind(("watch", "check-wake"), why).ws(ws));
}

fn wake_one(
    tick: &Tick<'_>,
    world: &dyn WakeWorld,
    acts: &mut dyn WakeActs,
    ws: &str,
    report: &mut WakeReport,
) -> Result<(), Refusal> {
    let Some(record) = tick
        .state
        .workspaces
        .get(ws)
        .filter(|record| !(tick.removing)(record))
    else {
        let dropped = rules::pending_entries(&wake::read(tick.meta, ws)).len();

        report.logs.push(format!(
            "check wake for {ws}: dropped {dropped} queued checks and their results. It is no longer a workspace"
        ));
        journal(
            tick,
            ws,
            Note::done,
            "dropped queued checks: no longer a workspace",
        );
        quiet(wake::update(tick.meta, ws, |_| Pending::default()));

        return Ok(());
    };
    quiet(wake::update(tick.meta, ws, |file| {
        rules::sweep_lost(file, &|check| world.live(ws, check), tick.now_ms)
    }));
    let file = wake::read(tick.meta, ws);
    let ready = rules::ready_batches(&file);
    let step = step_for(tick, world, ws, record, &file);

    if !matches!(step, Step::Deliver | Step::Store) && !ready.is_empty() {
        quiet(patch(tick.meta, ws, &rules::event_id(&ready), |event| {
            event.retry_at_ms = None;
        }));
    }

    match step {
        // no session to deliver to: keep the results, and count no refusal towards giving up
        Step::Deliver if !world.in_session() => Ok(()),
        Step::Deliver => {
            let job = Job {
                tick,
                ws,
                ready: &ready,
                id: rules::event_id(&ready),
                pane_open: world.pane_open(ws),
            };

            deliver_ready(&job, acts, report)
        }
        // no session to deliver to: the inbox holds them, and the waker thaws it when its reason
        // lets them
        Step::Store => {
            let job = Job {
                tick,
                ws,
                ready: &ready,
                id: rules::event_id(&ready),
                pane_open: true,
            };

            deliver_ready(&job, acts, report)
        }
        Step::Icebox => {
            acts.icebox(
                ws,
                &format!(
                    "its queued checks are still waiting ({}). overbridge thaws it with their results when they end",
                    pending_commands(&file)
                ),
            )?;
            journal(
                tick,
                ws,
                Note::done,
                "iceboxed to wait for its queued checks",
            );
            report.iceboxed.push(ws.to_owned());

            Ok(())
        }
        Step::Wait => Ok(()),
    }
}

/// Each workspace with a wake file; one failure never stops the next.
pub(crate) fn wake_tick(
    tick: &Tick<'_>,
    world: &dyn WakeWorld,
    acts: &mut dyn WakeActs,
) -> WakeReport {
    let mut report = WakeReport::default();

    if !tick.config.enabled {
        return report;
    }
    for ws in wake::workspaces(tick.meta) {
        if let Err(cause) = wake_one(tick, world, acts, &ws, &mut report) {
            journal(tick, &ws, Note::idle, cause.as_str());
            report.logs.push(format!("check wake for {ws}: {cause}"));
        }
    }

    if report.delivered.is_empty() && report.iceboxed.is_empty() {
        tick.log.note(&Note::idle(
            ("watch", "check-wake"),
            "no queued check result to deliver",
        ));
    }

    report
}

#[cfg(test)]
mod tests;
