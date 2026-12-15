//! The daemon's pass tick: every `PASS_TICK` it runs the due passes it owns on a blocking thread, one tick at a time, and
//! keeps the marker file current so the TS server leaves those passes to it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_proc::Procs;
use ob_proc::model::ProcInfo;
use tokio::runtime::Handle;

use crate::pass::{Marker, PassName, TickDeps, clear_marker, due_passes, run_passes, write_marker};
use crate::{usage_pass, usage_record};

/// The passes obd can run in-process today.
pub const SUPPORTED: [PassName; 1] = [PassName::Usage];

/// The real dependencies of one tick.
#[derive(Debug)]
struct SystemDeps {
    root: PathBuf,
    meta: PathBuf,
    interval_ms: f64,
    rt: Handle,
    started: Instant,
}

impl TickDeps for SystemDeps {
    type Procs = Vec<ProcInfo>;

    fn list_procs(&mut self) -> Option<Vec<ProcInfo>> {
        self.rt.block_on(Procs::system().list_default())
    }

    fn run(&mut self, pass: PassName, procs: Option<&Vec<ProcInfo>>) -> Result<(), String> {
        match (pass, procs) {
            (PassName::Usage, Some(procs)) => {
                let now = now_ms();
                let snapshot = usage_pass::sample(&self.root, &self.meta, procs, now);
                usage_pass::write_usage(&self.meta, &snapshot).map_err(|e| e.to_string())?;
                // the series is a view: a failing append never fails the pass that writes usage.json
                let deps = usage_record::RecordDeps {
                    meta: &self.meta,
                    interval_ms: self.interval_ms,
                    read_machine: &usage_record::read_machine,
                    load1: &usage_record::load1,
                    limits: &|| usage_record::read_limits(&self.meta),
                };
                if let Err(e) = usage_record::record_usage(&snapshot, &deps) {
                    tracing::warn!(error = %e, "could not record usage samples");
                }
                Ok(())
            }
            _ => Err(format!("the {} pass is not ported yet", pass.name())),
        }
    }

    fn job(&mut self, pass: PassName, ms: u64, ok: bool) {
        tracing::debug!(pass = pass.name(), ms, ok, "pass");
    }

    fn error(&mut self, pass: PassName, message: &str) {
        tracing::warn!(pass = pass.name(), message, "pass failed");
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// What the tick needs to run.
#[derive(Debug, Clone)]
pub struct Ticker {
    pub root: PathBuf,
    pub meta: PathBuf,
    pub owned: Vec<PassName>,
    pub pid: u32,
    /// How often the usage series records (`perf.usage-interval-seconds`).
    pub interval_ms: f64,
}

impl Ticker {
    /// Announce the passes this daemon owns.
    pub fn announce(&self) {
        let marker = Marker {
            pid: self.pid,
            passes: self.owned.clone(),
        };
        if let Err(e) = write_marker(&self.meta, &marker) {
            tracing::warn!(error = %e, "could not write the pass marker");
        }
    }

    pub fn retire(&self) {
        clear_marker(&self.meta, self.pid);
    }

    /// Run the passes now due on a blocking thread, unless the last tick is still running. A failed tick's passes
    /// are tried again at the next one.
    pub fn tick(
        self: &Arc<Self>,
        busy: &Arc<AtomicBool>,
        last: &Arc<std::sync::Mutex<HashMap<PassName, Duration>>>,
        epoch: Instant,
    ) {
        if busy.swap(true, Ordering::AcqRel) {
            tracing::debug!("pass tick skipped: the last one is still running");
            return;
        }
        let this = Arc::clone(self);
        let busy = Arc::clone(busy);
        let last = Arc::clone(last);
        let rt = Handle::current();
        tokio::task::spawn_blocking(move || {
            let now = epoch.elapsed();
            let due = {
                let Ok(mut last) = last.lock() else {
                    busy.store(false, Ordering::Release);
                    return;
                };
                let due = due_passes(&this.owned, &last, now);
                for p in &due {
                    last.insert(*p, now);
                }
                due
            };
            if !due.is_empty() {
                let mut deps = SystemDeps {
                    root: this.root.clone(),
                    meta: this.meta.clone(),
                    interval_ms: this.interval_ms,
                    rt,
                    started: Instant::now(),
                };
                if run_passes(&due, &mut deps) > 0
                    && let Ok(mut last) = last.lock()
                {
                    for p in &due {
                        last.remove(p);
                    }
                }
            }
            busy.store(false, Ordering::Release);
        });
    }
}
