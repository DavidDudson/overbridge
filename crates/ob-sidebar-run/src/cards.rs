//! The server's state cards, kept fresh in the background (`cardsFrom`, `readCards` and `CardFeed` of `src/state-card.ts`).

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ob_proto::gui::StateCard;
use serde_json::Value;

/// Reads the body of the `sidebar` view.
type Reader<'a> = dyn Fn() -> Result<Value> + Send + Sync + 'a;

/// Tells that the cards changed, or why a read failed, once the read behind a refresh ends.
type Done = Box<dyn FnOnce(Change) + Send>;

/// What one read of the feed changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Change {
    /// The cards differ from the last read.
    pub changed: bool,
    /// Why the read failed, when its message differs from the last failure's.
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

/// The cards of a `sidebar` view body, by workspace; a row with no card, or a malformed one, has none.
///
/// A progress block this build cannot read is dropped, so an unusable bar never costs a workspace its headline and chips.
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

/// The cards, read in the background so a poll never waits on a child. One read runs at a time; a failed read keeps the last cards.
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
    /// A feed over `read`.
    #[must_use]
    pub fn new(read: Box<Reader<'static>>) -> Self {
        Self {
            read: Arc::from(read),
            inner: Arc::default(),
        }
    }

    /// The cards read so far.
    #[must_use]
    pub fn current(&self) -> BTreeMap<String, StateCard> {
        locked(&self.inner).cards.clone()
    }

    /// Read once, here, unless a read is already running.
    #[must_use]
    pub fn read_once(&self) -> Change {
        Self::read_with(&self.read, &self.inner)
    }

    /// Read once on a thread of its own, unless a read is already running; `done` is told what changed.
    pub fn refresh(&self, done: Done) {
        let (read, inner) = (Arc::clone(&self.read), Arc::clone(&self.inner));

        if locked(&inner).busy {
            return;
        }

        std::thread::spawn(move || done(Self::read_with(&read, &inner)));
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

    /// Whether this read may run: false while another one does.
    fn claim(inner: &Mutex<Inner>) -> bool {
        let mut state = locked(inner);
        let free = !state.busy;

        state.busy = true;

        free
    }
}

/// The real reader: `<program> view sidebar`, bounded to `limit_secs`. A view or workspace the server does not know gives no cards.
///
/// # Errors
/// The child cannot start, runs out of time, fails, or answers something that is not a JSON object.
pub fn view_reader(program: &[String], limit_secs: u64) -> Box<Reader<'static>> {
    let program = program.to_vec();

    Box::new(move || {
        let (first, rest) = program
            .split_first()
            .ok_or_else(|| Error::other("no overbridge command"))?;
        let ran = Command::new("timeout")
            .args(["-k", "1", &limit_secs.to_string(), first])
            .args(rest)
            .args(["view", "sidebar"])
            .env("OVERBRIDGE_CALLER", "tui")
            .stdin(Stdio::null())
            .output()?;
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
