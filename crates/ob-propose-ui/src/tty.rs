//! The review pane's terminal loop (`reviewPane` in `src/change-proposal-run.ts`): raw mode, the alternate screen, input and a repaint
//! when the agent revises a proposal.

use std::io::{self, Write as _};

use ob_propose::{ApplyMode, Batch, ModelError, read_batch, update_batch};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::read;
use rustix::stdio::{stdin, stdout};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use crate::act::{ActDeps, act};
use crate::editor::open_editor;
use crate::input::{Input, decode};
use crate::text::{ENTER_SCREEN, LEAVE_SCREEN, frame};
use crate::ui::{Action, Room, UiState, body_height, body_of, current_of, screen, settle, step};

/// How often the pane looks at the batch for a revision the agent sent.
const POLL_MS: i64 = 400;

/// What the pane needs from the process.
pub struct Pane<'pane> {
    pub meta: &'pane std::path::Path,
    pub ws: &'pane str,
    pub apply: &'pane dyn Fn(&std::path::Path, &str, ApplyMode) -> Option<String>,
    pub alive: &'pane dyn Fn(u32) -> bool,
    pub type_text: &'pane dyn Fn(&str) -> bool,
    /// Asks the daemon to decide the proposal at its revision; false when it cannot, and the pane decides itself.
    pub remote: &'pane dyn Fn(u64, u64, &Action) -> bool,
}

impl std::fmt::Debug for Pane<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Pane")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

/// The terminal in raw mode; it goes back to how it was when this drops.
struct Raw {
    original: Termios,
    raw: Termios,
}

impl Raw {
    fn enter() -> io::Result<Self> {
        let original = tcgetattr(stdin())?;
        let mut raw = original.clone();

        raw.make_raw();
        tcsetattr(stdin(), OptionalActions::Flush, &raw)?;

        Ok(Self { original, raw })
    }

    fn suspend(&self) {
        match tcsetattr(stdin(), OptionalActions::Flush, &self.original) {
            Ok(()) | Err(_) => {}
        }
    }

    fn resume(&self) {
        match tcsetattr(stdin(), OptionalActions::Flush, &self.raw) {
            Ok(()) | Err(_) => {}
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.suspend();
    }
}

fn write_out(text: &str) -> bool {
    let mut out = io::stdout().lock();

    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
}

fn size() -> (usize, usize) {
    tcgetwinsize(stdout()).map_or((24, 80), |found| {
        (
            usize::from(found.ws_row)
                .max(1)
                .max(if found.ws_row == 0 { 24 } else { 1 }),
            if found.ws_col == 0 {
                80
            } else {
                usize::from(found.ws_col)
            },
        )
    })
}

fn set_ui(meta: &std::path::Path, ws: &str, pid: Option<u32>) {
    drop(update_batch::<ModelError>(meta, ws, |mut batch: Batch| {
        batch.ui = pid;

        Ok(batch)
    }));
}

enum Wait {
    Input(Vec<u8>),
    Tick,
    Gone,
}

fn wait_input() -> Wait {
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: POLL_MS * 1_000_000,
    };
    let input = stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];

    match poll(&mut fds, Some(&timeout)) {
        Ok(0) | Err(rustix::io::Errno::INTR) => Wait::Tick,
        Ok(_) => {
            let mut buffer = [0_u8; 4096];

            match read(stdin(), &mut buffer) {
                Ok(0) | Err(_) => Wait::Gone,
                Ok(count) => Wait::Input(buffer.get(..count).unwrap_or_default().to_vec()),
            }
        }
        Err(_) => Wait::Gone,
    }
}

enum Flow {
    Stay,
    Close,
}

/// A chunk of input, key by key; the frame is repainted after each.
fn handle_bytes(
    pane: &Pane<'_>,
    deps: &ActDeps<'_>,
    state: &mut UiState,
    last: &mut String,
    bytes: &[u8],
) -> Flow {
    for input in decode(&String::from_utf8_lossy(bytes)) {
        if matches!(handle(pane, deps, state, &input), Flow::Close) {
            return Flow::Close;
        }

        last.clear();
    }

    Flow::Stay
}

/// One input: a key that closes the pane, scrolls it, or decides the proposal on screen.
fn handle(pane: &Pane<'_>, deps: &ActDeps<'_>, state: &mut UiState, input: &Input) -> Flow {
    let batch = read_batch(pane.meta, pane.ws);
    let Some(proposal) = current_of(state, &batch) else {
        // nothing pending: any key closes once everything is decided; while a revision is awaited only q does
        let closes = matches!(input, Input::Key(key) if key == "q" || key == "ctrl-c");

        return if batch.is_done() || closes {
            Flow::Close
        } else {
            Flow::Stay
        };
    };
    let (rows, _) = size();
    let room = Room {
        body: body_of(&batch, Some(proposal)).len(),
        height: body_height(rows, Some(proposal), &batch),
    };
    let next = step(state, input, room);

    *state = next.state;

    match next.action {
        Action::Quit => return Flow::Close,
        Action::None => {}
        Action::Approve | Action::Deny | Action::Edit | Action::Change(_) => {
            let sent = !matches!(next.action, Action::Edit)
                && (pane.remote)(proposal.id, proposal.rev, &next.action);

            if !sent {
                drop(act(deps, proposal.id, proposal.rev, &next.action));
            }
            *state = settle(state.clone(), &read_batch(pane.meta, pane.ws));
        }
    }

    Flow::Stay
}

/// Runs the review pane until the user closes it. Returns at once when there is no terminal.
pub fn review_pane(pane: &Pane<'_>) {
    let Ok(raw) = Raw::enter() else { return };

    set_ui(pane.meta, pane.ws, Some(std::process::id()));
    write_out(ENTER_SCREEN);

    let mut state = settle(UiState::initial(), &read_batch(pane.meta, pane.ws));
    let mut last = String::new();
    let draw = |state: &UiState, last: &mut String| -> bool {
        let (rows, cols) = size();
        let painted = frame(
            &screen(state, &read_batch(pane.meta, pane.ws), rows, cols),
            rows,
            cols,
        );

        if painted == *last {
            return true;
        }

        let shown = write_out(&painted);

        *last = painted;

        shown
    };
    let edit = |abs: &std::path::Path, line: u64| {
        raw.suspend();
        write_out(LEAVE_SCREEN);

        let result = open_editor(abs, line);

        write_out(ENTER_SCREEN);
        raw.resume();

        result
    };
    let deps = ActDeps {
        meta: pane.meta,
        ws: pane.ws,
        apply: pane.apply,
        edit: &edit,
        alive: pane.alive,
        type_text: pane.type_text,
    };

    draw(&state, &mut last);

    loop {
        match wait_input() {
            Wait::Gone => break,
            Wait::Tick => state = settle(state, &read_batch(pane.meta, pane.ws)),
            Wait::Input(bytes) => {
                if matches!(
                    handle_bytes(pane, &deps, &mut state, &mut last, &bytes),
                    Flow::Close
                ) {
                    break;
                }
            }
        }

        if !draw(&state, &mut last) {
            break;
        }
    }

    write_out(LEAVE_SCREEN);
    set_ui(pane.meta, pane.ws, None);
}
