//! The daemon's pass tick: every `PASS_TICK` it runs the due passes it owns on a blocking thread, one tick at a time.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_proc::model::PROC_ENV_NAMES;
use ob_proc::model::ProcInfo;
use ob_proc::{ProcCache, Procs};
use tokio::runtime::Handle;

use crate::handler::Core;
use crate::job_record::{self, JobUse};
use ob_machine::pass::{self, TickDeps, due_passes, run_passes};
use ob_machine::reclaim_run::{self, Taken};
use ob_machine::{priority_run, reap_run, usage_pass, usage_record};

/// The passes obd can run in-process; `--own-pass` rejects any other.
pub const SUPPORTED: [pass::Name; 6] = [
    pass::Name::Usage,
    pass::Name::Reap,
    pass::Name::Reclaim,
    pass::Name::Priority,
    pass::Name::Tracker,
    pass::Name::Export,
];

/// What the scans keep between ticks: a long-lived process's command line and environment are read once, not every 10 s.
#[derive(Debug)]
pub struct ScanCaches {
    info: Mutex<ProcCache>,
    env: Mutex<ProcCache>,
}

impl Default for ScanCaches {
    fn default() -> Self {
        Self {
            info: Mutex::new(ProcCache::new(&PROC_ENV_NAMES, true)),
            env: Mutex::new(ProcCache::new(
                &[ob_machine::priority::WORKSPACE_ENV],
                false,
            )),
        }
    }
}

/// The real dependencies of one tick.
#[derive(Debug)]
struct SystemDeps {
    root: PathBuf,
    meta: PathBuf,
    interval_ms: f64,
    rt: Handle,
    caches: Arc<ScanCaches>,
    core: Arc<Core>,
    started: Instant,
    /// The usage pass's sample of this tick, which the reclaim pass reuses.
    taken: Option<Taken>,
}

impl TickDeps for SystemDeps {
    type Procs = Vec<ProcInfo>;

    fn list_procs(&mut self) -> Option<Vec<ProcInfo>> {
        let mut cache = self
            .caches
            .info
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        crate::meter::measure("pass", "procs", || {
            self.rt
                .block_on(Procs::system().list_default_cached(&mut cache))
        })
    }

    fn run(
        &mut self,
        pass: pass::Name,
        procs: Option<&Vec<ProcInfo>>,
    ) -> Result<(), pass::Failure> {
        crate::meter::measure("pass", pass.name(), || self.run_pass(pass, procs))
    }

    fn meter(&mut self) -> JobUse {
        JobUse::now()
    }

    fn job(&mut self, pass: pass::Name, ms: u64, failure: Option<&str>, used: JobUse) {
        if let Some(message) = failure {
            tracing::warn!(pass = pass.name(), message, "pass failed");
        }
        tracing::debug!(pass = pass.name(), ms, cpu_ms = used.cpu_ms, "pass");
        let record = job_record::record(pass, ms, failure.is_none(), epoch_ms(), used);
        // a view like the usage series: a full disk never fails the pass
        if let Err(err) = job_record::append(&self.meta, record, job_record::JOB_HISTORY_MAX_BYTES)
        {
            tracing::warn!(error = %err, pass = pass.name(), "could not record the job");
        }
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

impl SystemDeps {
    fn run_pass(
        &mut self,
        pass: pass::Name,
        procs: Option<&Vec<ProcInfo>>,
    ) -> Result<(), pass::Failure> {
        match (pass, procs) {
            (pass::Name::Usage, Some(procs)) => {
                let now = now_ms();
                let previous = self.core.usage().last();
                let measured = reclaim_run::measured(previous.as_deref(), now);
                let gpu = usage_record::sample_processes();
                // a failed sample must not leave reclaim an older one
                self.taken = None;
                let snapshot = usage_pass::sample(
                    &self.root,
                    &self.meta,
                    procs,
                    now,
                    usage_pass::Against {
                        previous: previous.as_deref(),
                        gpu: gpu.as_ref(),
                    },
                )
                .map_err(|fault| pass::Failure::from(fault.to_string()))?;
                self.taken = Some(Taken {
                    snapshot: snapshot.clone(),
                    measured,
                });
                self.core.usage().keep(snapshot.clone());
                self.core.events().publish("procs");
                // a killed MCP server or holder changes no file
                self.core.events().publish("components");
                // the series is a view: a failing append never fails the pass that writes usage.json
                let deps = usage_record::RecordDeps {
                    meta: &self.meta,
                    interval_ms: self.interval_ms,
                    read_machine: &usage_record::sample_machine,
                    load1: &usage_record::load1,
                    limits: &|| usage_record::read_limits(&self.meta),
                };
                if previous.is_some()
                    && let Err(err) = usage_record::record_usage(&snapshot, &deps)
                {
                    tracing::warn!(error = %err, "could not record usage samples");
                }
                Ok(())
            }
            (pass::Name::Reclaim, Some(procs)) => reclaim_run::run_reported(&reclaim_run::Pass {
                providers: crate::providers::PROVIDERS,
                root: &self.root,
                meta: &self.meta,
                rt: &self.rt,
                procs,
                taken: self.taken.as_ref(),
                previous: self.core.usage().last().as_deref(),
                held: self.core.machine().pressure().as_ref(),
                tops: self.core.tops(),
                now: now_ms(),
                dry_run: false,
            })
            .inspect_err(|_| self.core.machine().forget_pressure())
            .map(|report| {
                if let Some(pressure) = report.pressure {
                    self.core.machine().keep_pressure(pressure);
                }
            }),
            (pass::Name::Tracker, _) => {
                crate::tracker_run::start(&self.root, &self.rt, &self.core);
                Ok(())
            }
            (pass::Name::Reap, Some(procs)) => reap_run::run(
                &self.root,
                &self.meta,
                &self.rt,
                procs,
                crate::providers::PROVIDERS.vocabulary(),
            ),
            (pass::Name::Priority, procs) => priority_run::run(
                &self.root,
                &self.meta,
                &self.rt,
                &self.caches.env,
                priority_run::Seen {
                    shared: procs.map(Vec::as_slice),
                    tops: self.core.tops(),
                    vocabulary: crate::providers::PROVIDERS.vocabulary(),
                },
            )
            .map(|report| self.core.machine().keep_priority(report)),
            _ => Err(format!("the {} pass cannot run in the tick", pass.name()).into()),
        }
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |item| item.as_secs_f64() * 1000.0)
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |item| {
            u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
        })
}

/// What the tick needs to run.
#[derive(Debug, Clone)]
pub struct Ticker {
    pub root: PathBuf,
    pub meta: PathBuf,
    pub owned: Vec<pass::Name>,
    /// How often the usage series records (`perf.usage-interval-seconds`).
    pub interval_ms: f64,
    pub caches: Arc<ScanCaches>,
}

/// Clears the busy flag when the tick ends, however it ends (a panic included).
pub(crate) struct BusyGuard(pub(crate) Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Forget when `due` last ran, so the next tick tries them again.
fn release_due(last: &Mutex<HashMap<pass::Name, Duration>>, due: &[pass::Name]) {
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    for item in due {
        last.remove(item);
    }
}

impl Ticker {
    /// Let go of what the reclaim loop holds stopped: a stopped tree has no one left to continue it.
    pub fn retire(&self) {
        if self.owned.contains(&pass::Name::Reclaim) {
            let resumed = reclaim_run::resume_sleepers(&self.meta, &Handle::current());
            if !resumed.is_empty() {
                tracing::info!(workspaces = ?resumed, "continued what the reclaim loop held stopped");
            }
        }
    }

    /// Run the passes now due on a blocking thread, unless the last tick is still running. A failed tick's passes
    /// are tried again at the next one.
    pub fn tick(
        self: &Arc<Self>,
        core: Arc<Core>,
        busy: &Arc<AtomicBool>,
        last: &Arc<Mutex<HashMap<pass::Name, Duration>>>,
        epoch: Instant,
    ) {
        if busy.swap(true, Ordering::AcqRel) {
            tracing::debug!("pass tick skipped: the last one is still running");
            return;
        }
        let guard = BusyGuard(Arc::clone(busy));
        let this = Arc::clone(self);
        let last = Arc::clone(last);
        let rt = Handle::current();
        tokio::task::spawn_blocking(move || {
            let _busy = guard;
            let due = this.claim_due(&last, epoch.elapsed());
            let failed = if due.is_empty() {
                0
            } else {
                this.run_due(&due, rt, core)
            };
            if failed > 0 {
                release_due(&last, &due);
            }
        });
    }

    /// The passes due at `now`, marked as run at `now`.
    fn claim_due(
        &self,
        last: &Mutex<HashMap<pass::Name, Duration>>,
        now: Duration,
    ) -> Vec<pass::Name> {
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        let due = due_passes(&self.owned, &last, now);
        for item in &due {
            last.insert(*item, now);
        }
        due
    }

    /// Run `due` against the real system; returns the failure count.
    fn run_due(&self, due: &[pass::Name], rt: Handle, core: Arc<Core>) -> usize {
        let mut deps = SystemDeps {
            root: self.root.clone(),
            meta: self.meta.clone(),
            interval_ms: self.interval_ms,
            rt,
            caches: Arc::clone(&self.caches),
            core,
            started: Instant::now(),
            taken: None,
        };
        run_passes(due, &mut deps)
    }
}
