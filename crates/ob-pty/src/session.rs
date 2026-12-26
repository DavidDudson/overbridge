//! One hosted terminal: clients come and go, the child stays.

use std::io::{BufRead, Write};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::backend::{Backend, Control, ExitInfo, Signal, Spawned, Waiter};
use crate::error::Failure;
use crate::modes::Modes;
use crate::scrollback::Scrollback;
use crate::spec::{Size, Spawn};

/// Chunks a client may lag before it is dropped; it reattaches and replays the scrollback.
const CLIENT_QUEUE: usize = 256;
/// How long a reaped child's last output may drain before the exit is reported anyway.
const OUTPUT_GRACE: Duration = Duration::from_millis(250);
pub(crate) const READ_CHUNK: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Output(Vec<u8>),
    Exit(ExitInfo),
}

/// The replay (terminal modes restored once the ring has wrapped), then every later event, nothing missed between.
#[derive(Debug)]
pub struct Attachment {
    pub replay: Vec<u8>,
    pub events: Receiver<Event>,
}

struct Inner {
    scrollback: Scrollback,
    modes: Modes,
    clients: Vec<SyncSender<Event>>,
    exit: Option<ExitInfo>,
    /// The only client whose input and size count; the empty id is a client that names none (the HTTP routes).
    controller: Option<(String, u64)>,
    /// Counts claims, so a stream that ended after its client claimed again cannot release the newer claim.
    claims: u64,
}

pub struct Session {
    pid: Option<u32>,
    inner: Mutex<Inner>,
    writer: Mutex<Box<dyn Write + Send>>,
    control: Mutex<Box<dyn Control>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Session {
    /// # Errors
    /// [`Failure`] when the backend cannot start the child.
    pub fn start(
        backend: &dyn Backend,
        spec: &Spawn,
        size: Size,
        scrollback_cap: usize,
    ) -> Result<Arc<Self>, Failure> {
        Self::run(backend.spawn(spec, size)?, scrollback_cap)
    }

    /// The backend may keep the terminal under `id`.
    ///
    /// # Errors
    /// [`Failure`] when the backend cannot start the child.
    pub fn start_named(
        backend: &dyn Backend,
        id: &str,
        spec: &Spawn,
        size: Size,
        scrollback_cap: usize,
    ) -> Result<Arc<Self>, Failure> {
        Self::run(backend.spawn_named(id, spec, size)?, scrollback_cap)
    }

    /// For a terminal already running (a holder found again after a restart).
    ///
    /// # Errors
    /// [`Failure`] when a thread cannot be started.
    pub fn run(spawned: Spawned, scrollback_cap: usize) -> Result<Arc<Self>, Failure> {
        let session = Arc::new(Self {
            pid: spawned.pid,
            inner: Mutex::new(Inner {
                scrollback: Scrollback::new(scrollback_cap),
                modes: Modes::default(),
                clients: Vec::new(),
                exit: None,
                controller: None,
                claims: 0,
            }),
            writer: Mutex::new(spawned.writer),
            control: Mutex::new(spawned.control),
        });
        let (done, drained) = channel();
        let pump = Arc::clone(&session);
        let reader = spawned.reader;
        thread::Builder::new()
            .name("ob-pty-pump".into())
            .spawn(move || pump.pump(reader, &done))?;
        let watcher = Arc::clone(&session);
        let waiter = spawned.waiter;
        thread::Builder::new()
            .name("ob-pty-reap".into())
            .spawn(move || watcher.reap(waiter, &drained))?;

        Ok(session)
    }

    #[must_use]
    pub const fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// None while it runs.
    #[must_use]
    pub fn exit(&self) -> Option<ExitInfo> {
        lock(&self.inner).exit.clone()
    }

    #[must_use]
    pub fn running(&self) -> bool {
        self.exit().is_none()
    }

    fn pump(&self, mut reader: Box<dyn BufRead + Send>, done: &Sender<()>) {
        // Linux reports the last slave closing as an error on the master: it ends the stream like EOF
        while let Ok(chunk) = reader.fill_buf() {
            if chunk.is_empty() {
                break;
            }
            let len = chunk.len();
            let mut inner = lock(&self.inner);
            inner.scrollback.push(chunk);
            inner.modes.feed(chunk);
            inner.clients.retain(
                |slice| match slice.try_send(Event::Output(chunk.to_vec())) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
                },
            );
            drop(inner);
            reader.consume(len);
        }
        done.send(()).unwrap_or(());
    }

    /// A descendant that keeps the terminal open must not keep the session "running" or stop the supervisor
    /// restarting it, so the pump gets only a moment to drain.
    fn reap(&self, waiter: Box<dyn Waiter>, drained: &Receiver<()>) {
        let info = waiter.wait();
        drained.recv_timeout(OUTPUT_GRACE).unwrap_or(());
        let mut inner = lock(&self.inner);
        inner.exit = Some(info.clone());
        for client in inner.clients.drain(..) {
            // a full or gone client misses the exit; it learns it from `exit()` on reattach
            drop(client.try_send(Event::Exit(info.clone())));
        }
    }

    /// The session and its child stay.
    pub fn detach_clients(&self) {
        lock(&self.inner).clients.clear();
    }

    /// An ended session replays and then yields its exit.
    #[must_use]
    pub fn attach(&self) -> Attachment {
        let (tx, events) = sync_channel(CLIENT_QUEUE);
        let mut inner = lock(&self.inner);
        let mut replay = inner.scrollback.snapshot();
        if inner.scrollback.dropped() > 0 {
            // wrapped ring: the sequences that set the modes may be gone, so restate them
            replay.splice(0..0, inner.modes.enter(&replay).iter().copied());
            replay.extend(inner.modes.restore());
        }

        if let Some(info) = inner.exit.clone() {
            drop(tx.try_send(Event::Exit(info)));
        } else {
            inner.clients.push(tx);
        }
        drop(inner);

        Attachment { replay, events }
    }

    /// Only the controller's input and size reach the child. Claiming again refreshes; another client's hold is
    /// refused unless `take`. [`Session::release`] needs the returned token.
    ///
    /// # Errors
    /// [`Failure::Controlled`] when another client holds control and `take` is false.
    pub fn claim(&self, client: &str, take: bool) -> Result<u64, Failure> {
        let mut inner = lock(&self.inner);
        if let Some((holder, _)) = inner.controller.as_ref()
            && holder != client
            && !take
        {
            return Err(Failure::Controlled(holder.clone()));
        }
        inner.claims = inner.claims.saturating_add(1);
        let token = inner.claims;
        inner.controller = Some((client.to_owned(), token));
        drop(inner);

        Ok(token)
    }

    /// Only when `client` still holds the claim `token` named.
    pub fn release(&self, client: &str, token: u64) {
        let mut inner = lock(&self.inner);
        if inner
            .controller
            .as_ref()
            .is_some_and(|(holder, held)| holder == client && *held == token)
        {
            inner.controller = None;
        }
    }

    #[must_use]
    pub fn controller(&self) -> Option<String> {
        lock(&self.inner)
            .controller
            .as_ref()
            .map(|(client, _)| client.clone())
    }

    /// Anyone while nobody holds control, else only the holder.
    fn allowed(&self, client: &str) -> Result<(), Failure> {
        match lock(&self.inner).controller.as_ref() {
            Some((holder, _)) if holder != client => Err(Failure::Controlled(holder.clone())),
            _ => Ok(()),
        }
    }

    /// As a client that names none.
    ///
    /// # Errors
    /// As [`Session::write_as`].
    pub fn write(&self, data: &[u8]) -> Result<(), Failure> {
        self.write_as("", data)
    }

    /// A terminal's replies to the child's queries are input, so with two clients only the controller's arrives.
    ///
    /// # Errors
    /// [`Failure::Controlled`] when another client holds control; [`Failure::Ended`] when the child has exited;
    /// [`Failure::Io`] when the write or flush fails.
    pub fn write_as(&self, client: &str, data: &[u8]) -> Result<(), Failure> {
        self.allowed(client)?;
        if !self.running() {
            return Err(Failure::Ended);
        }
        let mut writer = lock(&self.writer);
        writer.write_all(data)?;
        writer.flush()?;
        drop(writer);

        Ok(())
    }

    /// As a client that names none.
    ///
    /// # Errors
    /// As [`Session::resize_as`].
    pub fn resize(&self, size: Size) -> Result<(), Failure> {
        self.resize_as("", size)
    }

    /// Attaching never resizes, so a viewer never changes what the controller sees.
    ///
    /// # Errors
    /// [`Failure::Controlled`] when another client holds control; [`Failure`] when the terminal rejects the size.
    pub fn resize_as(&self, client: &str, size: Size) -> Result<(), Failure> {
        self.allowed(client)?;

        lock(&self.control).resize(size)
    }

    /// # Errors
    /// [`Failure::Ended`] when the child has exited; otherwise the error from delivering the signal.
    pub fn signal(&self, signal: Signal) -> Result<(), Failure> {
        if !self.running() {
            return Err(Failure::Ended);
        }

        lock(&self.control).signal(signal)
    }

    /// For diagnostics.
    #[must_use]
    pub fn scrollback_dropped(&self) -> u64 {
        lock(&self.inner).scrollback.dropped()
    }
}
