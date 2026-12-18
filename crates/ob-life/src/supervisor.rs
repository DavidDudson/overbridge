//! The process side of `overbridge claude`: one agent child at a time, its process tree, and the signals the supervisor answers
//! (`runAgent`, `signalTree`, `stopAgent` and `waitTreeGone` of `src/commands.ts`).
//!
//! SIGINT is ignored here so Ctrl-C reaches the agent alone (a handler, unlike an ignore, is reset by the child's exec). SIGUSR2 is
//! `overbridge relaunch`: the agent's tree gets SIGTERM, then SIGKILL after [`RELAUNCH_KILL`]. SIGTERM and SIGHUP close the pane.

use std::collections::HashSet;
use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use ob_proc::Procs;
use ob_pty::policy::RELAUNCH_KILL;
use ob_pty::supervise::{Launcher, ProcRow, clear_launcher, descendants, write_launcher};
use rustix::process::{Pid, Signal, kill_process};
use tokio::process::{Child, Command};
use tokio::runtime::{Builder, Runtime};
use tokio::signal::unix::{Signal as Listener, SignalKind, signal};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::agent_invocation::Vars;

/// How often the tree of a stopped agent is looked at.
const TREE_POLL: Duration = Duration::from_millis(100);

/// What the supervisor was told while it waited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// `overbridge relaunch`: stop the agent so it starts again.
    Relaunch,
    /// The pane is closing: the exit code to end with, 128 plus the signal.
    Close { code: i32, signal: Signal },
}

/// The signals of the supervisor's whole life.
#[derive(Debug)]
pub(crate) struct Signals {
    interrupt: Listener,
    relaunch: Listener,
    terminate: Listener,
    hang_up: Listener,
}

impl Signals {
    /// # Errors
    /// A handler could not be installed.
    fn new() -> io::Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            relaunch: signal(SignalKind::user_defined2())?,
            terminate: signal(SignalKind::terminate())?,
            hang_up: signal(SignalKind::hangup())?,
        })
    }

    /// The next event that matters; Ctrl-C belongs to the agent and is dropped.
    async fn next(&mut self) -> Event {
        loop {
            tokio::select! {
                _ = self.interrupt.recv() => {}
                _ = self.relaunch.recv() => return Event::Relaunch,
                _ = self.terminate.recv() => return closing(Signal::TERM),
                _ = self.hang_up.recv() => return closing(Signal::HUP),
            }
        }
    }

    /// Drop a relaunch signal that came while no agent ran: it asked to stop an agent that was not there.
    async fn forget_relaunch(&mut self) {
        while matches!(
            timeout(Duration::ZERO, self.relaunch.recv()).await,
            Ok(Some(()))
        ) {}
    }

    /// Sleep `wait`; the exit code when the pane closes meanwhile.
    async fn pause(&mut self, wait: Duration) -> Option<i32> {
        let until = after(wait);

        loop {
            tokio::select! {
                () = sleep_until(until) => return None,
                event = self.next() => {
                    if let Event::Close { code, .. } = event {
                        return Some(code);
                    }
                }
            }
        }
    }
}

const fn closing(signal: Signal) -> Event {
    Event::Close {
        code: 128_i32.saturating_add(signal.as_raw()),
        signal,
    }
}

/// How the agent ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub(crate) code: i32,
    /// The signal that ended it, as `SIGTERM`.
    pub(crate) signal: Option<String>,
}

impl Ran {
    fn of(status: ExitStatus) -> Self {
        Self {
            code: status.code().unwrap_or(1),
            signal: status.signal().map(signal_name),
        }
    }
}

/// How a run of the agent ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ran(Ran),
    /// The pane closed: the agent's tree was signalled and the supervisor ends with this code.
    Closed(i32),
}

/// The name `signalCode` shows for a signal number.
pub(crate) fn signal_name(number: i32) -> String {
    const NAMES: [(i32, &str); 14] = [
        (1, "SIGHUP"),
        (2, "SIGINT"),
        (3, "SIGQUIT"),
        (4, "SIGILL"),
        (6, "SIGABRT"),
        (7, "SIGBUS"),
        (8, "SIGFPE"),
        (9, "SIGKILL"),
        (10, "SIGUSR1"),
        (11, "SIGSEGV"),
        (12, "SIGUSR2"),
        (13, "SIGPIPE"),
        (14, "SIGALRM"),
        (15, "SIGTERM"),
    ];

    NAMES
        .iter()
        .find(|(known, _)| *known == number)
        .map_or_else(
            || format!("signal {number}"),
            |(_, name)| (*name).to_owned(),
        )
}

fn sent(target: Pid, signal: Signal) -> bool {
    kill_process(target, signal).is_ok()
}

/// `wait` from now, saturating at now.
fn after(wait: Duration) -> Instant {
    let now = Instant::now();

    now.checked_add(wait).unwrap_or(now)
}

fn signal_all(pids: &[u32], signal: Signal) {
    for pid in pids {
        if let Some(target) = i32::try_from(*pid).ok().and_then(Pid::from_raw) {
            // a process that is already gone is fine
            sent(target, signal);
        }
    }
}

/// `pid` and everything under it.
async fn tree_of(pid: u32) -> Vec<u32> {
    let rows: Vec<ProcRow> = Procs::system()
        .list_procs()
        .await
        .iter()
        .map(|found| ProcRow {
            pid: found.pid,
            ppid: found.ppid,
        })
        .collect();

    std::iter::once(pid)
        .chain(descendants(pid, &rows))
        .collect()
}

/// One running agent: the processes signalled so far must be gone before the next start.
struct Agent {
    pid: u32,
    signalled: Vec<u32>,
    kill_at: Option<Instant>,
}

impl Agent {
    /// Signal the agent and everything under it: a dev-shell wrapper is the child, and the real agent is below it.
    async fn signal_tree(&mut self, signal: Signal) {
        let tree = tree_of(self.pid).await;

        for pid in &tree {
            if !self.signalled.contains(pid) {
                self.signalled.push(*pid);
            }
        }
        signal_all(&tree, signal);
    }

    async fn stop(&mut self) {
        self.signal_tree(Signal::TERM).await;
        self.kill_at = Some(after(RELAUNCH_KILL));
    }

    /// Answer an event; the exit code when it closes the pane.
    async fn handle(&mut self, event: Event) -> Option<i32> {
        match event {
            Event::Relaunch => {
                self.stop().await;

                None
            }
            Event::Close { code, signal } => {
                self.signal_tree(signal).await;

                Some(code)
            }
        }
    }

    async fn alive(&self) -> HashSet<u32> {
        Procs::system().pids_alive(&self.signalled).await
    }

    /// Wait until every signalled process has exited, killing what is left after [`RELAUNCH_KILL`].
    async fn wait_gone(&mut self, signals: &mut Signals) -> Option<i32> {
        let deadline = after(RELAUNCH_KILL);

        while !self.signalled.is_empty()
            && !self.alive().await.is_empty()
            && Instant::now() < deadline
        {
            tokio::select! {
                () = sleep(TREE_POLL) => {}
                event = signals.next() => {
                    if let Some(code) = self.handle(event).await {
                        return Some(code);
                    }
                }
            }
        }
        let left: Vec<u32> = self.alive().await.into_iter().collect();

        signal_all(&left, Signal::KILL);
        self.signalled.clear();

        None
    }

    /// Wait for the child while answering events; a stop that outlasts [`RELAUNCH_KILL`] ends in SIGKILL.
    async fn wait_child(
        &mut self,
        child: &mut Child,
        signals: &mut Signals,
        relaunches: bool,
    ) -> Result<Result<ExitStatus, i32>, io::Error> {
        loop {
            let until = self.kill_at;

            tokio::select! {
                status = child.wait() => return status.map(Ok),
                event = signals.next() => {
                    if event == Event::Relaunch && !relaunches {
                        continue;
                    }
                    if let Some(code) = self.handle(event).await {
                        return Ok(Err(code));
                    }
                }
                () = until_or_never(until) => {
                    self.kill_at = None;
                    self.signal_tree(Signal::KILL).await;
                }
            }
        }
    }
}

async fn until_or_never(at: Option<Instant>) {
    match at {
        Some(when) => sleep_until(when).await,
        None => std::future::pending().await,
    }
}

/// Where a workspace's supervisor records itself, so `overbridge relaunch` can find it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Recorded<'rec> {
    pub(crate) meta: &'rec Path,
    pub(crate) ws: &'rec str,
}

/// What to run: the argv, the folder and the env to add to this process's own.
#[derive(Debug)]
pub(crate) struct Run<'run> {
    pub(crate) cmd: &'run [String],
    pub(crate) cwd: &'run Path,
    pub(crate) env: &'run Vars,
}

/// Run the agent once on the terminal this process has. With `recorded` set this is a workspace's supervisor: it writes its launcher
/// file and a relaunch request stops the agent; without it only a closing pane does.
///
/// # Errors
/// The agent could not be started or waited for.
async fn run_agent(
    run: &Run<'_>,
    recorded: Option<Recorded<'_>>,
    signals: &mut Signals,
) -> io::Result<Outcome> {
    signals.forget_relaunch().await;
    let (program, args) = run
        .cmd
        .split_first()
        .ok_or_else(|| io::Error::other("the launch has no command"))?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(run.cwd)
        .envs(run.env)
        .spawn()?;
    let mine = std::process::id();
    let mut agent = Agent {
        pid: child.id().unwrap_or(0),
        signalled: Vec::new(),
        kill_at: None,
    };

    if let Some(spot) = recorded {
        // a launcher file that cannot be written only costs `relaunch` its way to this supervisor
        drop(write_launcher(
            spot.meta,
            spot.ws,
            Launcher {
                pid: mine,
                child: agent.pid,
            },
        ));
    }
    let done = finish(&mut agent, &mut child, signals, recorded.is_some()).await;

    if let Some(spot) = recorded {
        clear_launcher(spot.meta, spot.ws, mine);
    }

    done
}

async fn finish(
    agent: &mut Agent,
    child: &mut Child,
    signals: &mut Signals,
    relaunches: bool,
) -> io::Result<Outcome> {
    let status = match agent.wait_child(child, signals, relaunches).await? {
        Ok(status) => status,
        Err(code) => return Ok(Outcome::Closed(code)),
    };

    Ok(agent
        .wait_gone(signals)
        .await
        .map_or_else(|| Outcome::Ran(Ran::of(status)), Outcome::Closed))
}

/// The supervisor's runtime and signals: everything async stays in here, and the callers drive it from plain code.
#[derive(Debug)]
pub(crate) struct Supervisor {
    runtime: Runtime,
    signals: Signals,
}

impl Supervisor {
    /// # Errors
    /// The runtime or a signal handler could not be set up.
    pub(crate) fn new() -> io::Result<Self> {
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let signals = {
            let _entered = runtime.enter();

            Signals::new()?
        };

        Ok(Self { runtime, signals })
    }

    /// Run the agent once (see [`run_agent`]).
    ///
    /// # Errors
    /// The agent could not be started or waited for.
    pub(crate) fn run(
        &mut self,
        run: &Run<'_>,
        recorded: Option<Recorded<'_>>,
    ) -> io::Result<Outcome> {
        self.runtime
            .block_on(run_agent(run, recorded, &mut self.signals))
    }

    /// Wait `wait`; the exit code when the pane closes meanwhile.
    pub(crate) fn pause(&mut self, wait: Duration) -> Option<i32> {
        if wait.is_zero() {
            return None;
        }

        self.runtime.block_on(self.signals.pause(wait))
    }
}
