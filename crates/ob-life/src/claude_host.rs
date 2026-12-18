//! The pane's side of a hosted session: obd runs the agent, this process shows it (`runHosted` of `src/session-host.ts`).
//!
//! Once the host has the session, the keyboard goes to it in raw mode, a resize of the pane reaches it, and closing the pane (SIGHUP
//! or SIGTERM) asks it to stop the agent. The agent keeps running when this client goes.

use std::cell::RefCell;
use std::io::{Read as _, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use rustix::termios::{OptionalActions, Termios, isatty, tcgetattr, tcgetwinsize, tcsetattr};
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};

use crate::agent_invocation::{InvocationError, Vars, invoke};
use crate::failure::Failure;
use crate::hosted::{
    Hosted, POLL, TermSize, Terminal, forward_input, resize, run_hosted, terminate,
};
use crate::{Ctx, SocketApi};

/// What a pane without a size says, as the TypeScript client fell back to.
const FALLBACK: TermSize = TermSize { rows: 24, cols: 80 };
const INPUT_CHUNK: usize = 4096;

/// The pane's terminal while a session is shown in it.
struct Screen {
    api: SocketApi,
    ws: String,
    saved: Option<Termios>,
    /// The exit code a closing pane ends with; 0 while it is open.
    closed: Arc<AtomicI32>,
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

    /// Type what the user types into the session, until the keyboard closes.
    fn forward_keys(&self) {
        let api = self.api.clone();
        let ws = self.ws.clone();

        std::thread::spawn(move || type_into(&api, &ws));
    }

    /// Tell the session when the pane resizes, and stop its agent when the pane closes.
    fn watch_pane(&self) {
        let api = self.api.clone();
        let ws = self.ws.clone();
        let closed = Arc::clone(&self.closed);

        std::thread::spawn(move || watch_on_own_runtime(&api, &ws, &closed));
    }
}

/// Forward the keyboard to the session until it closes.
fn type_into(api: &SocketApi, ws: &str) {
    let mut buf = [0_u8; INPUT_CHUNK];
    let mut input = std::io::stdin().lock();

    while let Ok(read) = input.read(&mut buf) {
        let Some(typed) = buf.get(..read).filter(|typed| !typed.is_empty()) else {
            break;
        };

        forward_input(api, ws, typed);
    }
}

fn watch_on_own_runtime(api: &SocketApi, ws: &str, closed: &AtomicI32) -> bool {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| runtime.block_on(watch(api, ws, closed)))
        .is_ok()
}

async fn watch(api: &SocketApi, ws: &str, closed: &AtomicI32) -> std::io::Result<()> {
    let mut changed = signal(SignalKind::window_change())?;
    let mut term = signal(SignalKind::terminate())?;
    let mut hang_up = signal(SignalKind::hangup())?;

    loop {
        tokio::select! {
            _ = changed.recv() => {
                resize(api, ws, size_of_stdout());
            }
            _ = term.recv() => stop(api, ws, closed, 15),
            _ = hang_up.recv() => stop(api, ws, closed, 1),
        }
    }
}

fn stop(api: &SocketApi, ws: &str, closed: &AtomicI32, number: i32) {
    closed.store(128_i32.saturating_add(number), Ordering::SeqCst);
    terminate(api, ws);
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

    fn attached(&mut self) {
        self.raw_mode();
        self.forward_keys();
        self.watch_pane();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            set_mode(&std::io::stdin(), &saved);
        }
    }
}

/// Run `ws`'s agent in obd's session host and show it here until it ends for good: the agent's exit code, or none when the host does
/// not take the session (not enabled, no obd, an older one), and the caller supervises the agent itself.
///
/// # Errors
/// The invocation could not be built.
pub(crate) fn attempt(
    ctx: &mut Ctx<'_>,
    api: &SocketApi,
    ws: &str,
    first: &[String],
    env: &Vars,
) -> Result<Option<i32>, Failure> {
    let var = ctx.var;
    let meta = ctx.env.meta();
    let shared = RefCell::new(ctx);
    let invoke_for = |args: &[String]| {
        let mut guard = shared.borrow_mut();

        invoke(&mut guard, ws, args, env).map_err(InvocationError::of)
    };
    let hosted = Hosted {
        ws,
        meta: &meta,
        extra: first,
        invoke: &invoke_for,
        env,
    };
    let closed = Arc::new(AtomicI32::new(0));
    let mut screen = Screen {
        api: api.clone(),
        ws: ws.to_owned(),
        saved: None,
        closed: Arc::clone(&closed),
    };
    let wait = || std::thread::park_timeout(POLL);
    let ran = run_hosted(var, api, &hosted, &mut screen, &wait)
        .map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(ran.map(|code| match closed.load(Ordering::SeqCst) {
        0 => code,
        closing => closing,
    }))
}
