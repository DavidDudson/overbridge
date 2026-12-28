//! The server's state cards, refreshed in the background.

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result};
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ob_proto::gui::StateCard;
use serde_json::Value;

use crate::group::wait_group;

/// Reads the `sidebar` view body.
type Reader<'a> = dyn Fn() -> Result<Value> + Send + Sync + 'a;

/// Called when the read behind a refresh ends.
type Done = Box<dyn FnOnce(Change) + Send>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Change {
    /// The cards differ from the last read.
    pub changed: bool,
    /// Set only when the message differs from the last failure's.
    pub fault: Option<String>,
}

#[derive(Debug, Default)]
struct Inner {
    cards: BTreeMap<String, StateCard>,
    busy: bool,
    fault: Option<String>,
}

fn locked(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Cards by workspace; a row with a missing or malformed card has none.
///
/// An unreadable progress block is dropped alone, so the card keeps its headline and chips.
#[must_use]
pub fn cards_from(body: &Value) -> BTreeMap<String, StateCard> {
    let rows = body
        .get("workspaces")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    rows.iter()
        .filter_map(|row| {
            let name = row.get("ws")?.as_str()?;
            let state = row.get("state")?;
            let card = serde_json::from_value::<StateCard>(state.clone())
                .ok()
                .or_else(|| {
                    let mut bare = state.clone();

                    bare.as_object_mut()?.remove("progress");
                    serde_json::from_value::<StateCard>(bare).ok()
                })?;

            Some((name.to_owned(), card))
        })
        .collect()
}

/// Background reads, so a poll never waits on a child. One at a time; a failure keeps the last cards.
pub struct CardFeed {
    read: Arc<Reader<'static>>,
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for CardFeed {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CardFeed").finish_non_exhaustive()
    }
}

impl CardFeed {
    #[must_use]
    pub fn new(read: Box<Reader<'static>>) -> Self {
        Self {
            read: Arc::from(read),
            inner: Arc::default(),
        }
    }

    #[must_use]
    pub fn current(&self) -> BTreeMap<String, StateCard> {
        locked(&self.inner).cards.clone()
    }

    /// Reads on this thread, unless a read is running.
    #[must_use]
    pub fn read_once(&self) -> Change {
        Self::read_with(&self.read, &self.inner)
    }

    /// Reads on a new thread unless one is running; `done` gets the change.
    pub fn refresh(&self, done: Done) {
        let (read, inner) = (Arc::clone(&self.read), Arc::clone(&self.inner));

        if locked(&inner).busy {
            return;
        }

        thread::spawn(move || done(Self::read_with(&read, &inner)));
    }

    fn read_with(read: &Arc<Reader<'static>>, inner: &Mutex<Inner>) -> Change {
        if !Self::claim(inner) {
            return Change::default();
        }

        let outcome = read().map(|body| cards_from(&body));
        let mut state = locked(inner);

        state.busy = false;

        let change = match outcome {
            Ok(next) => {
                state.fault = None;

                let changed = next != state.cards;

                if changed {
                    state.cards = next;
                }

                Change {
                    changed,
                    fault: None,
                }
            }
            Err(failure) => {
                let message = failure.to_string();
                let fresh = state.fault.as_deref() != Some(message.as_str());

                state.fault = Some(message.clone());

                Change {
                    changed: false,
                    fault: fresh.then_some(message),
                }
            }
        };

        drop(state);

        change
    }

    /// False while another read runs.
    fn claim(inner: &Mutex<Inner>) -> bool {
        let mut state = locked(inner);
        let free = !state.busy;

        state.busy = true;

        free
    }
}

/// Both outputs of `command`, run with no stdin in its own group and ended at `limit`.
fn output_within(command: &mut Command, limit: Duration) -> Result<Output> {
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // on their own threads, so a full pipe never stalls the child
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = wait_group(&mut child, limit)
        .ok_or_else(|| Error::new(ErrorKind::TimedOut, "ob view sidebar: timed out"))?;

    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = pipe {
            drop(open.read_to_end(&mut bytes));
        }

        bytes
    })
}

/// Runs `<program> view sidebar`, bounded to `limit_secs`. An unknown view or workspace gives no cards.
///
/// # Errors
/// The child cannot start, runs out of time, fails, or answers something that is not a JSON object.
pub fn view_reader(program: &[String], limit_secs: u64) -> Box<Reader<'static>> {
    let program = program.to_vec();

    Box::new(move || {
        let (first, rest) = program
            .split_first()
            .ok_or_else(|| Error::other("no overbridge command"))?;
        let mut command = Command::new(first);
        command
            .args(rest)
            .args(["view", "sidebar"])
            .env("OVERBRIDGE_CALLER", "tui");
        let ran = output_within(&mut command, Duration::from_secs(limit_secs))?;
        let stderr = String::from_utf8_lossy(&ran.stderr);

        if ran.status.success() {
            return serde_json::from_slice::<Value>(&ran.stdout)
                .ok()
                .filter(Value::is_object)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "ob view sidebar: the reply is not an object",
                    )
                });
        }

        if stderr.lines().any(|line| {
            line.starts_with("overbridge: no view ")
                || line.starts_with("overbridge: no workspace ")
        }) {
            return Ok(Value::Null);
        }

        Err(Error::other(format!(
            "ob view sidebar: {}",
            stderr.lines().next().unwrap_or("failed")
        )))
    })
}
