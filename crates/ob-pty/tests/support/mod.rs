//! A scripted terminal: the test feeds output and ends the child; no process runs.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, SendError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ob_pty::{Control, ExitInfo, PtyBackend, PtyError, Signal, Size, SpawnSpec, Spawned, Waiter};

pub(crate) struct Fake {
    pub(crate) out: Option<Sender<Vec<u8>>>,
    exit: Sender<ExitInfo>,
    pub(crate) written: Arc<Mutex<Vec<u8>>>,
    pub(crate) signals: Arc<Mutex<Vec<Signal>>>,
    pub(crate) sizes: Arc<Mutex<Vec<Size>>>,
}

impl Fake {
    pub(crate) fn emit(&self, bytes: &[u8]) -> Result<(), SendError<Vec<u8>>> {
        match &self.out {
            Some(out) => out.send(bytes.to_vec()),
            None => Ok(()),
        }
    }

    /// The child exits but a descendant still holds the terminal: the output stream stays open.
    pub(crate) fn exit_leaving_stream_open(&self, code: i32) -> Result<(), SendError<ExitInfo>> {
        self.exit.send(ExitInfo {
            code: Some(code),
            signal: None,
        })
    }

    /// The child exits: the output stream ends, then the wait returns.
    pub(crate) fn finish(&mut self, code: i32) -> Result<(), SendError<ExitInfo>> {
        self.out = None;
        self.exit.send(ExitInfo {
            code: Some(code),
            signal: None,
        })
    }
}

struct Pipe(Receiver<Vec<u8>>, Vec<u8>);

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.is_empty() {
            match self.0.recv() {
                Ok(chunk) => self.1 = chunk,
                Err(_) => return Ok(0),
            }
        }
        let len = self.1.len().min(buf.len());
        for (slot, byte) in buf.iter_mut().zip(self.1.drain(..len)) {
            *slot = byte;
        }

        Ok(len)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        locked(&self.0).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Ctl {
    signals: Arc<Mutex<Vec<Signal>>>,
    sizes: Arc<Mutex<Vec<Size>>>,
}

impl Control for Ctl {
    fn resize(&self, size: Size) -> Result<(), PtyError> {
        locked(&self.sizes).push(size);
        Ok(())
    }

    fn signal(&self, signal: Signal) -> Result<(), PtyError> {
        locked(&self.signals).push(signal);
        Ok(())
    }
}

struct Wait(Receiver<ExitInfo>);

impl Waiter for Wait {
    fn wait(self: Box<Self>) -> ExitInfo {
        self.0.recv().unwrap_or(ExitInfo {
            code: None,
            signal: None,
        })
    }
}

/// Hands each spawned fake to the test through `take`.
#[derive(Clone, Default)]
pub(crate) struct FakePty {
    made: Arc<Mutex<Vec<Fake>>>,
}

impl FakePty {
    pub(crate) fn take(&self) -> Fake {
        locked(&self.made).remove(0)
    }
}

impl PtyBackend for FakePty {
    fn spawn(&self, _spec: &SpawnSpec, _size: Size) -> Result<Spawned, PtyError> {
        let (out, rx) = channel();
        let (exit, exit_rx) = channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let signals = Arc::new(Mutex::new(Vec::new()));
        let sizes = Arc::new(Mutex::new(Vec::new()));
        locked(&self.made).push(Fake {
            out: Some(out),
            exit,
            written: Arc::clone(&written),
            signals: Arc::clone(&signals),
            sizes: Arc::clone(&sizes),
        });

        Ok(Spawned {
            pid: Some(4242),
            reader: Box::new(Pipe(rx, Vec::new())),
            writer: Box::new(Sink(written)),
            control: Box::new(Ctl { signals, sizes }),
            waiter: Box::new(Wait(exit_rx)),
        })
    }
}

pub(crate) fn spec() -> SpawnSpec {
    SpawnSpec {
        argv: vec!["claude".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    }
}
