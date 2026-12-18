//! The periodic passes the TS server runs in a `pass-tick` child, scheduled in-process.
//!
//! Ports `src/pass-schedule.ts`
//! (`due_passes`) and `runPasses` from `src/pass-tick.ts`, plus the marker file that tells the TS server which passes
//! obd has taken over so it stops spawning a child for them.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::job_record::JobUse;

/// The passes, in run order: usage first (reclaim and its machine loop read its sample), reap before reclaim so its
/// process list is not read stale after reclaim has ended build trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PassName {
    Usage,
    Reap,
    Reclaim,
    Priority,
    /// The live stats export: not a tick pass (it has its own timer, `export::TICK`), but ownable, so the marker can tell the
    /// TS server to stop its own exporter.
    Export,
}

/// The tick passes, in run order.
pub const PASS_ORDER: [PassName; 4] = [
    PassName::Usage,
    PassName::Reap,
    PassName::Reclaim,
    PassName::Priority,
];

/// How often the tick fires; the TS server's `PASS_TICK_MS`.
pub const PASS_TICK: Duration = Duration::from_secs(10);

/// A tick may fire a little early; a pass within this of its beat still counts as due.
pub const TICK_SLACK: Duration = Duration::from_secs(1);

impl PassName {
    /// The pass's own beat (`USAGE_PASS_MS`, `REAP_PASS_MS`, `RECLAIM_PASS_MS`, `PRIORITY_PASS_MS` in TS).
    #[must_use]
    pub const fn every(self) -> Duration {
        match self {
            Self::Usage => Duration::from_secs(10),
            Self::Reap => Duration::from_secs(60),
            Self::Reclaim | Self::Priority => Duration::from_secs(20),
            Self::Export => crate::export::TICK,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Reap => "reap",
            Self::Reclaim => "reclaim",
            Self::Priority => "priority",
            Self::Export => "export",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        PASS_ORDER
            .into_iter()
            .chain([Self::Export])
            .find(|item| item.name() == text)
    }

    /// Whether this pass reads the shared process list (priority reads its own).
    #[must_use]
    pub const fn uses_proc_list(self) -> bool {
        !matches!(self, Self::Priority | Self::Export)
    }
}

/// The passes (among `owned`) whose beat has come, in run order; one never run (no entry in `last`) is due. Times are
/// monotonic offsets from any fixed start.
#[must_use]
pub fn due_passes<State: std::hash::BuildHasher>(
    owned: &[PassName],
    last: &HashMap<PassName, Duration, State>,
    now: Duration,
) -> Vec<PassName> {
    PASS_ORDER
        .into_iter()
        .filter(|item| owned.contains(item))
        .filter(|item| {
            last.get(item)
                .is_none_or(|at| now.saturating_sub(*at) >= item.every().saturating_sub(TICK_SLACK))
        })
        .collect()
}

/// What a tick runs; real ones are in the daemon, so a test can count the process scans.
/// Error a pass, effect or export run reports; the message is for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassError(String);

impl std::fmt::Display for PassError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PassError {}

impl From<String> for PassError {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for PassError {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

pub trait TickDeps {
    type Procs;

    /// The shared process list; `None` when it cannot be read.
    fn list_procs(&mut self) -> Option<Self::Procs>;
    /// Run one pass over the shared list (priority gets it only when another pass made one, else `None`: it reads its own).
    ///
    /// # Errors
    ///
    /// Returns the pass failure as a `PassError`.
    fn run(&mut self, pass: PassName, procs: Option<&Self::Procs>) -> Result<(), PassError>;
    /// What this process has used so far; a pass's cost is the difference of two readings.
    fn meter(&mut self) -> JobUse;
    /// Record how long a pass took and what it cost; `failure` is why it did not run clean.
    fn job(&mut self, pass: PassName, ms: u64, failure: Option<&str>, used: JobUse);
    fn now_ms(&mut self) -> u64;
}

/// Run `names` in pass order: one process list serves every pass that reads it. Returns the failure count.
pub fn run_passes<Data: TickDeps>(names: &[PassName], deps: &mut Data) -> usize {
    let wanted: Vec<PassName> = PASS_ORDER
        .into_iter()
        .filter(|item| names.contains(item))
        .collect();
    // the shared process scan counts with the first pass, as in the TS meter
    let mut mark = deps.meter();
    let procs = wanted
        .iter()
        .any(|item| item.uses_proc_list())
        .then(|| deps.list_procs())
        .flatten();
    let needs_list = wanted.iter().any(|item| item.uses_proc_list());
    let mut failed = 0;

    for pass in wanted {
        let started = deps.now_ms();
        let result = if pass.uses_proc_list() && procs.is_none() && needs_list {
            Err("could not list processes".into())
        } else if pass.uses_proc_list() || pass == PassName::Priority {
            // priority takes the list when one was made for another pass, and reads its own otherwise
            deps.run(pass, procs.as_ref())
        } else {
            deps.run(pass, None)
        };
        let failure = result.err();

        if failure.is_some() {
            failed += 1;
        }
        let ms = deps.now_ms().saturating_sub(started);
        let now = deps.meter();
        let failure = failure.map(|err| err.to_string());
        deps.job(pass, ms, failure.as_deref(), now.since(mark));
        mark = now;
    }
    failed
}

/// What the marker file says: the daemon that wrote it and the passes it runs in-process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub pid: u32,
    pub passes: Vec<PassName>,
    /// Epoch ms of the last clean tick; the TS server ignores a marker older than its `MARKER_MAX_AGE_MS` (60 s).
    pub at: u64,
}

/// The TS server ignores a marker older than this (`MARKER_MAX_AGE_MS`).
pub const MARKER_MAX_AGE_MS: u64 = 60_000;

/// Whether the marker at `meta` is `pid`'s, fresh at `now_ms` and names `pass`: the TS server has left `pass` to this daemon.
#[must_use]
pub fn owns(meta: &Path, pid: u32, now_ms: u64, pass: PassName) -> bool {
    fs::read_to_string(marker_path(meta))
        .ok()
        .and_then(|time| serde_json::from_str::<Marker>(&time).ok())
        .is_some_and(|item| {
            item.pid == pid
                && now_ms.saturating_sub(item.at) <= MARKER_MAX_AGE_MS
                && item.passes.contains(&pass)
        })
}

/// `<meta>/obd-passes.json`, read by the TS server.
#[must_use]
pub fn marker_path(meta: &Path) -> PathBuf {
    meta.join("obd-passes.json")
}

/// Write the marker atomically.
///
/// # Errors
///
/// Returns `Err` when the marker cannot be serialised or written.
pub fn write_marker(meta: &Path, marker: &Marker) -> std::io::Result<()> {
    let file = marker_path(meta);
    ob_fs::write_atomic(&file, serde_json::to_string(marker)?.as_bytes()).map_err(Into::into)
}

/// Remove the marker when it is still ours (a successor's stays).
pub fn clear_marker(meta: &Path, pid: u32) {
    let file = marker_path(meta);
    let ours = fs::read_to_string(&file)
        .ok()
        .and_then(|time| serde_json::from_str::<Marker>(&time).ok())
        .is_some_and(|item| item.pid == pid);
    if ours {
        let _removed = fs::remove_file(&file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const fn text(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[rstest]
    #[case::never_run(&[], 100, &[PassName::Usage, PassName::Reap, PassName::Reclaim, PassName::Priority])]
    #[case::beats_not_come(&[(PassName::Usage, 95), (PassName::Reap, 95), (PassName::Reclaim, 95), (PassName::Priority, 95)], 100, &[])]
    #[case::slack_counts(&[(PassName::Usage, 91), (PassName::Reap, 41), (PassName::Reclaim, 81), (PassName::Priority, 81)], 100, &[PassName::Usage, PassName::Reap, PassName::Reclaim, PassName::Priority])]
    #[case::only_reap_waits(&[(PassName::Usage, 90), (PassName::Reap, 50), (PassName::Reclaim, 80), (PassName::Priority, 80)], 100, &[PassName::Usage, PassName::Reclaim, PassName::Priority])]
    fn due(#[case] last: &[(PassName, u64)], #[case] now: u64, #[case] want: &[PassName]) {
        let last: HashMap<_, _> = last
            .iter()
            .map(|(item, time)| (*item, text(*time)))
            .collect();

        assert_eq!(due_passes(&PASS_ORDER, &last, text(now)), want);
    }

    #[test]
    fn due_only_lists_passes_obd_owns() {
        let got = due_passes(
            &[PassName::Priority, PassName::Usage],
            &HashMap::new(),
            text(0),
        );

        assert_eq!(got, [PassName::Usage, PassName::Priority]);
    }

    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        list_ok: bool,
        fail: Option<PassName>,
        clock: u64,
        cpu: u64,
    }

    impl TickDeps for Fake {
        type Procs = u8;

        fn list_procs(&mut self) -> Option<u8> {
            self.calls.push("list".into());
            self.list_ok.then_some(7)
        }
        fn run(&mut self, pass: PassName, procs: Option<&u8>) -> Result<(), PassError> {
            self.calls.push(format!(
                "{}:{}",
                pass.name(),
                procs.map_or_else(|| "none".to_owned(), u8::to_string)
            ));
            if self.fail == Some(pass) {
                Err("boom".into())
            } else {
                Ok(())
            }
        }
        fn meter(&mut self) -> JobUse {
            self.cpu += 3;
            JobUse {
                cpu_ms: self.cpu,
                children: 0,
                gh: 0,
            }
        }
        fn job(&mut self, pass: PassName, ms: u64, failure: Option<&str>, used: JobUse) {
            if let Some(message) = failure {
                self.calls.push(format!("err:{}:{message}", pass.name()));
            }
            self.calls.push(format!(
                "job:{}:{ms}:{}:{}",
                pass.name(),
                failure.is_none(),
                used.cpu_ms
            ));
        }
        fn now_ms(&mut self) -> u64 {
            self.clock += 5;
            self.clock
        }
    }

    #[test]
    fn one_list_serves_every_pass_in_order_and_priority_gets_none() {
        let mut item = Fake {
            list_ok: true,
            ..Fake::default()
        };

        let failed = run_passes(
            &[PassName::Priority, PassName::Reclaim, PassName::Usage],
            &mut item,
        );

        assert_eq!(failed, 0);
        assert_eq!(
            item.calls,
            [
                "list",
                "usage:7",
                "job:usage:5:true:3",
                "reclaim:7",
                "job:reclaim:5:true:3",
                "priority:7",
                "job:priority:5:true:3"
            ]
        );
    }

    #[test]
    fn priority_alone_reads_no_list() {
        let mut item = Fake::default();

        run_passes(&[PassName::Priority], &mut item);

        assert_eq!(item.calls, ["priority:none", "job:priority:5:true:3"]);
    }

    #[test]
    fn unreadable_list_fails_list_passes_but_not_priority() {
        let mut item = Fake::default();

        let failed = run_passes(&[PassName::Usage, PassName::Priority], &mut item);

        assert_eq!(failed, 1);
        assert_eq!(
            item.calls,
            [
                "list",
                "err:usage:could not list processes",
                "job:usage:5:false:3",
                "priority:none",
                "job:priority:5:true:3"
            ]
        );
    }

    #[test]
    fn a_failing_pass_does_not_stop_the_next() {
        let mut item = Fake {
            list_ok: true,
            fail: Some(PassName::Usage),
            ..Fake::default()
        };

        let failed = run_passes(&[PassName::Usage, PassName::Reap], &mut item);

        assert_eq!(failed, 1);
        assert_eq!(
            item.calls,
            [
                "list",
                "usage:7",
                "err:usage:boom",
                "job:usage:5:false:3",
                "reap:7",
                "job:reap:5:true:3"
            ]
        );
    }

    #[test]
    fn marker_round_trips_and_only_its_owner_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let item = Marker {
            pid: 42,
            passes: vec![PassName::Usage],
            at: 1500,
        };

        write_marker(dir.path(), &item).unwrap();
        assert_eq!(
            fs::read_to_string(marker_path(dir.path())).unwrap(),
            r#"{"pid":42,"passes":["usage"],"at":1500}"#
        );

        clear_marker(dir.path(), 7);
        assert!(marker_path(dir.path()).exists());
        clear_marker(dir.path(), 42);
        assert!(!marker_path(dir.path()).exists());
    }
}
