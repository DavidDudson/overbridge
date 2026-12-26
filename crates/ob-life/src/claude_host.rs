//! The pane's side of a hosted session: obd runs the agent, this process shows it.
//!
//! Once hosted, the keyboard goes to it in raw mode, pane resizes reach it, and closing the pane (SIGHUP or
//! SIGTERM) asks it to stop the agent. The agent keeps running when this client goes.

use ob_ws::LaunchRole;
use std::cell::RefCell;
use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread::JoinHandle;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::termios::{OptionalActions, Termios, isatty, tcgetattr, tcgetwinsize, tcsetattr};
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};

use crate::agent_invocation::{InvocationError, Vars, invoke};
use crate::failure::Failure;
use crate::hosted::{
    Hosted, POLL, TermSize, Terminal, enabled, host_pane, input_session, join_running,
    resize_session, run_hosted, session_running, terminate_session,
};
use crate::{Ctx, SocketApi};

/// The size used when the pane reports none.
const FALLBACK: TermSize = TermSize { rows: 24, cols: 80 };
const INPUT_CHUNK: usize = 4096;
/// How long a thread of the pane waits before it looks whether the session is still shown.
const DETACH_CHECK: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 100_000_000,
};

/// The pane's terminal while a session is shown in it.
struct Screen {
    api: SocketApi,
    id: String,
    saved: Option<Termios>,
    /// The exit code a closing pane ends with; 0 while it is open.
    closed: Arc<AtomicI32>,
    /// Set once the session is no longer shown, which ends `threads`.
    detached: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

/// Apply `mode` to the terminal; one that refuses is left as it is.
fn set_mode(terminal: &std::io::Stdin, mode: &Termios) -> bool {
    tcsetattr(terminal, OptionalActions::Now, mode).is_ok()
}

fn size_of_stdout() -> TermSize {
    tcgetwinsize(std::io::stdout()).map_or(FALLBACK, |found| TermSize {
        rows: if found.ws_row == 0 {
            FALLBACK.rows
        } else {
            found.ws_row
        },
        cols: if found.ws_col == 0 {
            FALLBACK.cols
        } else {
            found.ws_col
        },
    })
}

impl Screen {
    fn new(api: SocketApi, id: String) -> Self {
        Self {
            api,
            id,
            saved: None,
            closed: Arc::new(AtomicI32::new(0)),
            detached: Arc::new(AtomicBool::new(false)),
            threads: Vec::new(),
        }
    }

    /// The exit code of a pane that ran a session ending with `code`: the closing signal's when it closed.
    fn exit_code(&self, code: i32) -> i32 {
        match self.closed.load(Ordering::SeqCst) {
            0 => code,
            closing => closing,
        }
    }

    fn raw_mode(&mut self) {
        let stdin = std::io::stdin();

        if !isatty(&stdin) {
            return;
        }
        let Ok(saved) = tcgetattr(&stdin) else {
            return;
        };
        let mut raw = saved.clone();

        raw.make_raw();
        self.saved = Some(saved);
        set_mode(&stdin, &raw);
    }

    /// Type what the user types into the session, until the keyboard closes or the pane detaches.
    fn forward_keys(&mut self) {
        let api = self.api.clone();
        let id = self.id.clone();
        let detached = Arc::clone(&self.detached);

        self.threads.push(std::thread::spawn(move || {
            forward_input(&api, &id, &detached);
        }));
    }

    /// Tell the session when the pane resizes, and stop its agent when the pane closes.
    fn watch_pane(&mut self) {
        let api = self.api.clone();
        let id = self.id.clone();
        let closed = Arc::clone(&self.closed);
        let detached = Arc::clone(&self.detached);

        self.threads.push(std::thread::spawn(move || {
            watch_on_own_runtime(&api, &id, &closed, &detached);
        }));
    }
}

/// Forward the keyboard to the session until it closes or `detached` is set.
///
/// Reads the descriptor itself: `std::io::stdin` buffers, which would keep keys from the next reader.
fn forward_input(api: &SocketApi, id: &str, detached: &AtomicBool) {
    let mut buf = [0_u8; INPUT_CHUNK];
    let input = std::io::stdin();

    while !detached.load(Ordering::SeqCst) {
        let mut ready = [PollFd::new(&input, PollFlags::IN)];

        match poll(&mut ready, Some(&DETACH_CHECK)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(read) = rustix::io::read(&input, &mut buf) else {
            break;
        };
        let Some(typed) = buf.get(..read).filter(|typed| !typed.is_empty()) else {
            break;
        };

        input_session(api, id, typed);
    }
}

fn watch_on_own_runtime(
    api: &SocketApi,
    id: &str,
    closed: &AtomicI32,
    detached: &AtomicBool,
) -> bool {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| runtime.block_on(watch(api, id, closed, detached)))
        .is_ok()
}

async fn watch(
    api: &SocketApi,
    id: &str,
    closed: &AtomicI32,
    detached: &AtomicBool,
) -> std::io::Result<()> {
    let mut changed = signal(SignalKind::window_change())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut hang_up = signal(SignalKind::hangup())?;

    let pause = std::time::Duration::from_millis(100);

    while !detached.load(Ordering::SeqCst) {
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            _ = changed.recv() => {
                resize_session(api, id, size_of_stdout());
            }
            _ = term.recv() => stop(api, id, closed, 15),
            _ = hang_up.recv() => stop(api, id, closed, 1),
        }
    }

    Ok(())
}

fn stop(api: &SocketApi, id: &str, closed: &AtomicI32, number: i32) {
    closed.store(128_i32.saturating_add(number), Ordering::SeqCst);
    terminate_session(api, id);
}

impl Terminal for Screen {
    fn size(&self) -> TermSize {
        size_of_stdout()
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut out = std::io::stdout().lock();

        drop(out.write_all(bytes));
        drop(out.flush());
    }

    fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst) != 0
    }

    fn attached(&mut self) {
        self.raw_mode();
        self.forward_keys();
        self.watch_pane();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.detached.store(true, Ordering::SeqCst);
        for thread in self.threads.drain(..) {
            drop(thread.join());
        }
        if let Some(saved) = self.saved.take() {
            set_mode(&std::io::stdin(), &saved);
        }
    }
}

/// Run `ws`'s agent in obd's session host, shown here until it ends for good.
///
/// Returns its exit code, or none when the host does not take it (not enabled, no obd, an older one) and the
/// caller supervises the agent.
///
/// # Errors
/// The invocation could not be built.
pub(crate) fn attempt(
    ctx: &mut Ctx<'_>,
    api: &SocketApi,
    ws: &str,
    (role, first): (LaunchRole, &[String]),
    env: &Vars,
) -> Result<Option<i32>, Failure> {
    let var = ctx.var;
    let meta = ctx.env.meta();
    let api = &api.clone().holding(obd::holder_run::holders_dir(&meta));
    let shared = RefCell::new(ctx);
    let invoke_for = |args: &[String]| {
        let mut guard = shared.borrow_mut();

        invoke(&mut guard, ws, role, args, env).map_err(InvocationError::of)
    };
    let hosted = Hosted {
        ws,
        meta: &meta,
        extra: first,
        invoke: &invoke_for,
        env,
    };
    let mut screen = Screen::new(api.clone(), ob_pty::agent_id(ws));
    let wait = || std::thread::park_timeout(POLL);
    let ran = run_hosted(var, api, &hosted, &mut screen, &wait)
        .map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(ran.map(|code| screen.exit_code(code)))
}

/// How showing an orchestration session that already ran ended.
pub(crate) enum Joined {
    /// The pane closed: the exit code to end with.
    Closed(i32),
    /// The session ended.
    Ended,
}

/// Shows orchestration tab `tab`'s session here while obd or a holder runs it; none when nothing does.
pub(crate) fn join(ctx: &Ctx<'_>, api: &SocketApi, tab: &str) -> Option<Joined> {
    if !enabled(ctx.var) {
        return None;
    }
    let api = api
        .clone()
        .holding(obd::holder_run::holders_dir(&ctx.env.meta()));
    let id = ob_pty::orchestration_id(tab);
    let mut screen = Screen::new(api.clone(), id.clone());
    let wait = || std::thread::park_timeout(POLL);
    let code = join_running(&api, &id, &mut screen, &wait)?;

    Some(if screen.closed() {
        Joined::Closed(screen.exit_code(code))
    } else {
        Joined::Ended
    })
}

/// Run `argv` as `ws`'s review pane in obd's session host, shown here until it ends; closing this pane stops
/// it.
///
/// Returns its exit code, or none when the host does not take it (no obd, an older one) and the caller shows
/// the pane.
#[must_use]
pub fn host_propose(
    api: &SocketApi,
    ws: &str,
    argv: &[String],
    cwd: &std::path::Path,
    env: &Vars,
) -> Option<i32> {
    let id = ob_pty::propose_id(ws);
    let size = size_of_stdout();
    let body = serde_json::json!({
        "id": id,
        "argv": argv,
        "cwd": cwd.to_string_lossy(),
        "env": env,
        "rows": size.rows,
        "cols": size.cols,
    });
    let mut screen = Screen::new(api.clone(), id.clone());
    let wait = || std::thread::park_timeout(POLL);

    host_pane(api, &id, &body, &mut screen, &wait).map(|code| screen.exit_code(code))
}

/// Whether obd runs the review pane of `ws` right now; none when it cannot be asked.
#[must_use]
pub fn propose_open(api: &SocketApi, ws: &str) -> Option<bool> {
    session_running(api, &ob_pty::propose_id(ws))
}
