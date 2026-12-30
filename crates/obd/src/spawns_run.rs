//! Counts the processes the machine starts.
//!
//! A thread reads the kernel's process events and writes one record a minute. Where the kernel refuses them (and off
//! Linux) it records obd's own spawn sites and marks the others to record theirs.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "linux")]
use ob_machine::spawns_record::{Source, record};
use ob_machine::spawns_record::{fallback_marker, flush_sites};

/// How long a read waits, so the thread sees a stop.
#[cfg(target_os = "linux")]
const STOP_CHECK: Duration = Duration::from_millis(500);
const EVERY: Duration = Duration::from_secs(60);

/// Dropping it stops the thread and waits for its last record.
#[derive(Debug)]
pub struct Watch {
    stop: Option<Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::warn!("the process spawn count ended early");
        }
    }
}

fn stopped(stop: &Receiver<()>) -> bool {
    matches!(stop.try_recv(), Err(TryRecvError::Disconnected))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

fn warn(result: std::io::Result<()>) {
    if let Err(err) = result {
        tracing::warn!(error = %err, "could not record the process spawns");
    }
}

fn sites(meta: &Path, stop: &Receiver<()>) {
    let marker = fallback_marker(meta);
    warn(std::fs::write(&marker, ""));
    while matches!(stop.recv_timeout(EVERY), Err(RecvTimeoutError::Timeout)) {
        warn(flush_sites(meta, now_ms()));
    }
    warn(flush_sites(meta, now_ms()));
}

#[cfg(target_os = "linux")]
mod kernel {
    use std::time::Instant;

    use ob_meter::spawns::{Seen, Tracker, program_name};
    use ob_proc::connector::{Connector, Event, Received};

    use super::{EVERY, Path, Receiver, Source, fallback_marker, now_ms, record, stopped, warn};

    fn seen(pid: u32) -> Option<Seen> {
        let (parent, comm, mut args) = ob_proc::read::ProcFs::system()?.command(pid)?;
        if !args.is_empty() {
            args.remove(0);
        }
        Some(Seen {
            parent,
            program: program_name(comm.as_ref()),
            args,
        })
    }

    pub(super) fn listen(meta: &Path, connector: &Connector, stop: &Receiver<()>) {
        warn(match std::fs::remove_file(fallback_marker(meta)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        });
        let mut tracker = Tracker::default();
        let mut lost: u64 = 0;
        let mut since = Instant::now();
        loop {
            let mut ended = stopped(stop);
            match connector.receive() {
                Ok(Received::Event(Event::Fork { parent, child })) => {
                    tracker.fork(parent, child, &seen);
                }
                Ok(Received::Event(Event::Exec { pid })) => tracker.exec(pid, &seen),
                Ok(Received::Event(Event::Exit { pid })) => tracker.exit(pid),
                Ok(Received::Event(Event::Ack { .. }) | Received::Idle | Received::Ignored) => {}
                Ok(Received::Lost) => {
                    lost = lost.saturating_add(1);
                    tracker.forget();
                }
                Err(err) => {
                    tracing::warn!(error = %err, "the process events ended");
                    ended = true;
                }
            }
            if ended || since.elapsed() >= EVERY {
                since = Instant::now();
                // the kernel saw obd's own spawns already
                drop(ob_meter::spawns::drain_sites());
                warn(record(
                    meta,
                    now_ms(),
                    Source::Kernel,
                    lost,
                    &tracker.drain(),
                ));
                lost = 0;
            }
            if ended {
                return;
            }
        }
    }
}

fn run(meta: &Path, stop: &Receiver<()>) {
    #[cfg(target_os = "linux")]
    match ob_proc::connector::Connector::open(STOP_CHECK) {
        Ok(connector) => kernel::listen(meta, &connector, stop),
        Err(err) => {
            tracing::info!(error = %err, "no process events: counting overbridge's own spawns");
        }
    }
    // also where the events end for good
    if !stopped(stop) {
        sites(meta, stop);
    }
}

/// Starts the counting thread; dropping the result stops it. A thread that cannot start is logged
/// and gives none, which is only a gap on the Perf tab.
#[must_use]
pub fn start(meta: PathBuf) -> Option<Watch> {
    let (sender, stop) = channel();
    let thread = thread::Builder::new()
        .name("spawns".to_owned())
        .spawn(move || run(&meta, &stop))
        .inspect_err(|err| tracing::warn!(error = %err, "could not count process spawns"))
        .ok()?;
    Some(Watch {
        stop: Some(sender),
        thread: Some(thread),
    })
}
