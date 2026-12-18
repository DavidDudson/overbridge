//! One hosted terminal: output goes to a scrollback and to every attached client; clients come and go, the child stays.

use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::backend::{Control, ExitInfo, PtyBackend, Signal, Waiter};
use crate::error::PtyError;
use crate::scrollback::Scrollback;
use crate::spec::{Size, SpawnSpec};

/// Chunks an attached client may lag behind before it is dropped (it reattaches and replays the scrollback).
const CLIENT_QUEUE: usize = 256;
/// How long a reaped child's last output may take to drain before the exit is reported anyway.
const OUTPUT_GRACE: Duration = Duration::from_millis(250);
const READ_CHUNK: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Output(Vec<u8>),
    Exit(ExitInfo),
}

/// What an attach returns: the screen so far, then everything after it, with nothing missed in between.
#[derive(Debug)]
pub struct Attachment {
    pub replay: Vec<u8>,
    pub events: Receiver<Event>,
}

struct Inner {
    scrollback: Scrollback,
    clients: Vec<SyncSender<Event>>,
    exit: Option<ExitInfo>,
}

/// A running or ended terminal session.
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
    /// Start `spec` and begin pumping its output.
    ///
    /// # Errors
    ///
    /// [`PtyError`] when the backend cannot start the child.
    pub fn start(
        backend: &dyn PtyBackend,
        spec: &SpawnSpec,
        size: Size,
        scrollback_cap: usize,
    ) -> Result<Arc<Self>, PtyError> {
        let spawned = backend.spawn(spec, size)?;
        let session = Arc::new(Self {
            pid: spawned.pid,
            inner: Mutex::new(Inner {
                scrollback: Scrollback::new(scrollback_cap),
                clients: Vec::new(),
                exit: None,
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

    /// How it ended, or none while it runs.
    #[must_use]
    pub fn exit(&self) -> Option<ExitInfo> {
        lock(&self.inner).exit.clone()
    }

    #[must_use]
    pub fn running(&self) -> bool {
        self.exit().is_none()
    }

    fn pump(&self, mut reader: Box<dyn Read + Send>, done: &Sender<()>) {
        let mut buf = vec![0_u8; READ_CHUNK];
        // an error on the master is how Linux reports the last slave closing: it ends the stream like EOF does
        while let Ok(len) = reader.read(&mut buf) {
            let Some(chunk) = buf.get(..len).filter(|slice| !slice.is_empty()) else {
                break;
            };
            let mut inner = lock(&self.inner);
            inner.scrollback.push(chunk);
            inner.clients.retain(
                |slice| match slice.try_send(Event::Output(chunk.to_vec())) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
                },
            );
        }
        done.send(()).unwrap_or(());
    }

    /// Record the exit as soon as the child is reaped, after giving the pump a moment to drain what it wrote last. A
    /// descendant that keeps the terminal open must not keep the session "running" or stop the supervisor restarting it.
    fn reap(&self, waiter: Box<dyn Waiter>, drained: &Receiver<()>) {
        let info = waiter.wait();
        drained.recv_timeout(OUTPUT_GRACE).unwrap_or(());
        let mut inner = lock(&self.inner);
        inner.exit = Some(info.clone());
        for client in inner.clients.drain(..) {
            // a client that is full or gone misses the exit; it learns it from `exit()` on reattach
            drop(client.try_send(Event::Exit(info.clone())));
        }
    }

    /// Join the session: the scrollback now and the live events after it. An ended session replays and then yields its exit.
    #[must_use]
    pub fn attach(&self) -> Attachment {
        let (tx, events) = sync_channel(CLIENT_QUEUE);
        let mut inner = lock(&self.inner);
        let replay = inner.scrollback.snapshot();

        if let Some(info) = inner.exit.clone() {
            drop(tx.try_send(Event::Exit(info)));
        } else {
            inner.clients.push(tx);
        }
        drop(inner);

        Attachment { replay, events }
    }

    /// Send keystrokes to the child.
    ///
    /// # Errors
    ///
    /// [`PtyError::Ended`] when the child has exited; [`PtyError::Io`] when the write or flush fails.
    pub fn write(&self, data: &[u8]) -> Result<(), PtyError> {
        if !self.running() {
            return Err(PtyError::Ended);
        }
        let mut writer = lock(&self.writer);
        writer.write_all(data)?;
        writer.flush()?;
        drop(writer);

        Ok(())
    }

    /// Resize the terminal.
    ///
    /// # Errors
    ///
    /// [`PtyError`] when the terminal rejects the new size.
    pub fn resize(&self, size: Size) -> Result<(), PtyError> {
        lock(&self.control).resize(size)
    }

    /// Signal the child and its session.
    ///
    /// # Errors
    ///
    /// [`PtyError::Ended`] when the child has exited; otherwise the error from delivering the signal.
    pub fn signal(&self, signal: Signal) -> Result<(), PtyError> {
        if !self.running() {
            return Err(PtyError::Ended);
        }

        lock(&self.control).signal(signal)
    }

    /// Bytes the scrollback has pushed out, for diagnostics.
    #[must_use]
    pub fn scrollback_dropped(&self) -> u64 {
        lock(&self.inner).scrollback.dropped()
    }
}
