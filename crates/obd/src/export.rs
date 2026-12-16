//! The live stats export: when one is due and the one-at-a-time loop around it. Ports `dueExport` and `createExporter` of
//! `src/server-export.ts`, pure over injected deps so a test fakes the clock and every read.

use crate::pass::PassError;
use std::time::Duration;

use serde::Serialize;

use crate::export_status::{Failure, Status, Success, after_failure, after_success};

/// How often the daemon asks whether an export is due; the TS server's `EXPORT_TICK_MS`.
pub const TICK: Duration = Duration::from_secs(15);

/// At most one export per this: a full export re-reads every workspace's history.
pub const MIN_INTERVAL_MS: u64 = 60_000;

/// How often an export reads `gh` for PR state and lifecycle; the others use the links snapshots.
pub const ONLINE_INTERVAL_MS: u64 = 60 * 60_000;

/// Whether an export reads `gh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Offline,
    Online,
}

impl Mode {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Online => "online",
        }
    }

    /// The `stats export` arguments for a live export in this mode.
    #[must_use]
    pub const fn args(self) -> &'static [&'static str] {
        match self {
            Self::Offline => &["--offline"],
            Self::Online => &[],
        }
    }
}

/// What the schedule reads. Times are epoch ms; file times are rounded up, which keeps `>` against a whole ms exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub now: u64,
    /// Newest change to the history files: turns and check runs.
    pub history_at: u64,
    /// Newest change to the links snapshots. Every export rewrites them, so they count only when newer than the last
    /// export's end; that catches a removal's snapshot without one export triggering the next.
    pub links_at: u64,
    pub last_start_at: u64,
    pub last_end_at: u64,
    /// The last online attempt, failed or not, so a failing one waits out its interval.
    pub online_at: u64,
    pub gh_paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intervals {
    pub min_ms: u64,
    pub online_ms: u64,
}

impl Default for Intervals {
    fn default() -> Self {
        Self {
            min_ms: MIN_INTERVAL_MS,
            online_ms: ONLINE_INTERVAL_MS,
        }
    }
}

/// Which export is due, or none.
#[must_use]
pub const fn due_export(o: &Due, i: &Intervals) -> Option<Mode> {
    if o.now.saturating_sub(o.last_start_at) < i.min_ms {
        return None;
    }
    if !o.gh_paused && o.now.saturating_sub(o.online_at) >= i.online_ms {
        return Some(Mode::Online);
    }
    let changed =
        o.last_start_at == 0 || o.history_at > o.last_start_at || o.links_at > o.last_end_at;
    if changed { Some(Mode::Offline) } else { None }
}

/// Reads the file times and the rate-limit state that fill a `Due`.
pub trait Watch {
    fn history_at(&mut self) -> u64;
    fn links_at(&mut self) -> u64;
    /// Whether `gh` is paused by a rate limit: an online export waits, an offline one still runs.
    fn gh_paused(&mut self) -> bool;
}

/// The status file. It is read on every tick, because a full `stats export` by hand writes it too.
pub trait Store {
    fn read_status(&mut self) -> Option<Status>;
    fn write_status(&mut self, status: &Status) -> std::io::Result<()>;
    /// The export file the status describes.
    fn path(&self) -> String;
}

/// What an export does and says.
pub trait Run {
    /// Run one export; the lines written, or why it failed.
    fn run(&mut self, mode: Mode) -> Result<u64, PassError>;
    fn now(&mut self) -> u64;
    fn log(&mut self, line: &str);
}

/// Everything the exporter needs; the daemon's real ones are in `export_run`.
pub trait Deps: Watch + Store + Run {}

impl<T: Watch + Store + Run> Deps for T {}

/// The counters `/status` shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    pub runs: u64,
    /// When the last export started, 0 before the first.
    pub last_at: u64,
    pub last_ms: u64,
    pub last_mode: Option<Mode>,
    pub last_error: Option<String>,
}

#[derive(Debug, Default)]
struct Attempted {
    start: u64,
    end: u64,
    online: u64,
}

/// One export at a time: a failure waits out the interval like a success.
#[derive(Debug, Default)]
pub struct Exporter {
    intervals: Intervals,
    attempted: Attempted,
    counters: Counters,
}

impl Exporter {
    #[must_use]
    pub fn new(intervals: Intervals) -> Self {
        Self {
            intervals,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    /// The status after one run. It is read again after the run, so an export by hand that finished during it is built on, not overwritten.
    fn run_once<D: Deps>(&mut self, deps: &mut D, mode: Mode, started_at: u64) -> Status {
        let path = deps.path();
        match deps.run(mode) {
            Ok(lines) => {
                self.counters.last_error = None;
                let duration_ms = deps.now().saturating_sub(started_at);
                after_success(
                    deps.read_status().as_ref(),
                    &Success {
                        path: &path,
                        mode,
                        started_at,
                        duration_ms,
                        lines,
                    },
                )
            }
            Err(error) => {
                let error = error.to_string();
                deps.log(&format!("stats export ({}) failed: {error}", mode.name()));
                let status = after_failure(
                    deps.read_status().as_ref(),
                    &Failure {
                        path: &path,
                        mode,
                        at: started_at,
                        error: &error,
                    },
                );
                self.counters.last_error = Some(error);
                status
            }
        }
    }

    /// Run an export if one is due; whether one ran.
    pub fn tick<D: Deps>(&mut self, deps: &mut D) -> bool {
        let now = deps.now();
        // what this daemon attempted; the status on disk may be newer, from an export run by hand
        let disk = deps.read_status();
        let due = Due {
            now,
            history_at: deps.history_at(),
            links_at: deps.links_at(),
            last_start_at: self
                .attempted
                .start
                .max(disk.as_ref().map_or(0, |s| s.exported_at)),
            last_end_at: self
                .attempted
                .end
                .max(disk.as_ref().map_or(0, Status::ended_at)),
            online_at: self
                .attempted
                .online
                .max(disk.as_ref().map_or(0, |s| s.online_at)),
            gh_paused: deps.gh_paused(),
        };
        let Some(mode) = due_export(&due, &self.intervals) else {
            return false;
        };

        self.attempted.start = now;
        if mode == Mode::Online {
            self.attempted.online = now;
        }
        let status = self.run_once(deps, mode, now);

        self.attempted.end = deps.now();
        self.counters.runs += 1;
        self.counters.last_at = now;
        self.counters.last_ms = self.attempted.end.saturating_sub(now);
        self.counters.last_mode = Some(mode);

        if let Err(e) = deps.write_status(&status) {
            deps.log(&format!("stats export status not written: {e}"));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const HOUR: u64 = 3_600_000;
    const T: u64 = 1_760_000_000_000;

    fn due(f: impl FnOnce(&mut Due)) -> Option<Mode> {
        let mut o = Due {
            now: T,
            history_at: T - 500_000,
            links_at: T - 500_000,
            last_start_at: T - 200_000,
            last_end_at: T - 190_000,
            online_at: T - 1_000_000,
            gh_paused: false,
        };
        f(&mut o);
        due_export(&o, &Intervals::default())
    }

    #[rstest]
    #[case::nothing_changed(|_o: &mut Due| {}, None)]
    #[case::the_first_run_reads_gh(|o: &mut Due| { o.last_start_at = 0; o.online_at = 0; }, Some(Mode::Online))]
    #[case::the_first_run_while_paused_is_offline(|o: &mut Due| { o.last_start_at = 0; o.online_at = 0; o.gh_paused = true; }, Some(Mode::Offline))]
    #[case::inside_the_minimum_nothing_runs(|o: &mut Due| { o.last_start_at = T - 59_999; o.history_at = T; }, None)]
    #[case::at_the_minimum_a_change_runs(|o: &mut Due| { o.last_start_at = T - 60_000; o.history_at = T; }, Some(Mode::Offline))]
    #[case::the_hour_makes_it_online(|o: &mut Due| { o.online_at = T - HOUR; }, Some(Mode::Online))]
    #[case::just_under_the_hour_is_not(|o: &mut Due| { o.online_at = T - HOUR + 1; }, None)]
    #[case::paused_waits_the_hour_out(|o: &mut Due| { o.online_at = T - 2 * HOUR; o.gh_paused = true; }, None)]
    #[case::paused_still_exports_a_change_offline(|o: &mut Due| { o.online_at = T - 2 * HOUR; o.gh_paused = true; o.history_at = T - 1; }, Some(Mode::Offline))]
    #[case::history_after_the_start(|o: &mut Due| { o.history_at = T - 199_999; }, Some(Mode::Offline))]
    #[case::history_at_the_start_is_not_new(|o: &mut Due| { o.history_at = T - 200_000; }, None)]
    #[case::links_after_the_end(|o: &mut Due| { o.links_at = T - 189_999; }, Some(Mode::Offline))]
    #[case::links_at_the_end_are_the_exports_own(|o: &mut Due| { o.links_at = T - 190_000; }, None)]
    fn which_export_is_due(#[case] edit: fn(&mut Due), #[case] want: Option<Mode>) {
        assert_eq!(due(edit), want);
    }

    /// Scripted deps: a clock that moves only when told, and a status store the run can change.
    struct Fake {
        clock: u64,
        history_at: u64,
        links_at: u64,
        paused: bool,
        status: Option<Status>,
        results: Vec<Result<u64, PassError>>,
        ran: Vec<(u64, Mode)>,
        run_takes: u64,
        during_run: Option<Status>,
        write_fails: bool,
        logs: Vec<String>,
    }

    impl Fake {
        fn new(clock: u64) -> Self {
            Self {
                clock,
                history_at: 0,
                links_at: 0,
                paused: false,
                status: None,
                results: Vec::new(),
                ran: Vec::new(),
                run_takes: 2_000,
                during_run: None,
                write_fails: false,
                logs: Vec::new(),
            }
        }
    }

    impl Watch for Fake {
        fn history_at(&mut self) -> u64 {
            self.history_at
        }
        fn links_at(&mut self) -> u64 {
            self.links_at
        }
        fn gh_paused(&mut self) -> bool {
            self.paused
        }
    }

    impl Run for Fake {
        fn run(&mut self, mode: Mode) -> Result<u64, PassError> {
            self.ran.push((self.clock, mode));
            self.clock += self.run_takes;
            if let Some(s) = self.during_run.take() {
                self.status = Some(s);
            }
            if self.results.is_empty() {
                Ok(10)
            } else {
                self.results.remove(0)
            }
        }
        fn now(&mut self) -> u64 {
            self.clock
        }
        fn log(&mut self, line: &str) {
            self.logs.push(line.to_owned());
        }
    }

    impl Store for Fake {
        fn read_status(&mut self) -> Option<Status> {
            self.status.clone()
        }
        fn write_status(&mut self, status: &Status) -> std::io::Result<()> {
            if self.write_fails {
                return Err(std::io::Error::other("disk full"));
            }
            self.status = Some(status.clone());
            Ok(())
        }
        fn path(&self) -> String {
            "/m/export/overbridge-stats.jsonl".to_owned()
        }
    }

    fn summary(d: &Fake) -> Option<(u64, Mode, u64, u64)> {
        d.status
            .as_ref()
            .map(|s| (s.exported_at, s.mode, s.online_at, s.duration_ms))
    }

    #[test]
    fn a_run_writes_the_status_and_the_next_tick_waits() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);

        assert!(ex.tick(&mut d));
        assert_eq!(summary(&d), Some((T, Mode::Online, T, 2_000)));
        assert_eq!(d.status.as_ref().map(|s| s.lines), Some(10));

        d.clock = T + 15_000;
        d.history_at = T + 14_000;
        assert!(!ex.tick(&mut d), "a change inside the minute waits");
        assert_eq!(d.ran, vec![(T, Mode::Online)]);
    }

    #[test]
    fn a_later_change_runs_offline_and_keeps_the_online_time() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        assert!(ex.tick(&mut d));

        d.clock = T + 75_000;
        d.history_at = T + 70_000;
        assert!(ex.tick(&mut d));

        assert_eq!(summary(&d), Some((T + 75_000, Mode::Offline, T, 2_000)));
        assert_eq!(ex.counters().runs, 2);
        assert_eq!(ex.counters().last_mode, Some(Mode::Offline));
        assert_eq!(ex.counters().last_ms, 2_000);
    }

    #[test]
    fn a_failure_keeps_the_last_success_and_waits_out_the_interval() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        assert!(ex.tick(&mut d));

        d.results.push(Err("gh exploded".into()));
        d.clock = T + 75_000;
        d.history_at = T + 70_000;
        assert!(ex.tick(&mut d));

        let s = d.status.clone().unwrap();
        assert_eq!(
            (s.exported_at, s.error.as_deref(), s.failed_at),
            (T, Some("gh exploded"), Some(T + 75_000))
        );
        assert_eq!(ex.counters().last_error.as_deref(), Some("gh exploded"));
        assert_eq!(
            d.logs,
            vec!["stats export (offline) failed: gh exploded".to_owned()]
        );

        d.clock = T + 100_000;
        assert!(!ex.tick(&mut d), "the failed run counts as the last start");

        d.clock = T + 140_000;
        d.history_at = T + 139_000;
        assert!(ex.tick(&mut d));
        assert_eq!(ex.counters().last_error, None);
        assert_eq!(d.status.unwrap().error, None);
    }

    #[test]
    fn a_failed_online_run_waits_the_hour_before_reading_gh_again() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        d.results.push(Err("rate limited".into()));
        assert!(ex.tick(&mut d));

        d.clock = T + 120_000;
        d.history_at = T + 100_000;
        assert!(ex.tick(&mut d));

        assert_eq!(d.ran, vec![(T, Mode::Online), (T + 120_000, Mode::Offline)]);
    }

    #[test]
    fn an_export_by_hand_during_the_run_is_built_on_not_overwritten() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        assert!(ex.tick(&mut d));

        d.clock = T + 75_000;
        d.history_at = T + 70_000;
        d.during_run = d.status.clone().map(|s| Status {
            online_at: T + 76_000,
            ..s
        });
        assert!(ex.tick(&mut d));

        assert_eq!(
            summary(&d),
            Some((T + 75_000, Mode::Offline, T + 76_000, 2_000))
        );
    }

    #[test]
    fn a_status_written_by_hand_holds_the_schedule_off() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        d.status = Some(Status {
            v: 1,
            path: d.path(),
            exported_at: T - 10_000,
            mode: Mode::Online,
            lines: 3,
            duration_ms: 1_000,
            online_at: T - 10_000,
            error: None,
            failed_at: None,
        });
        d.history_at = T - 5_000;

        assert!(!ex.tick(&mut d));
        assert_eq!(d.ran, vec![]);
    }

    #[test]
    fn a_status_that_cannot_be_written_is_logged_and_the_run_still_counts() {
        let mut ex = Exporter::default();
        let mut d = Fake::new(T);
        d.write_fails = true;

        assert!(ex.tick(&mut d));
        assert_eq!(ex.counters().runs, 1);
        assert_eq!(
            d.logs,
            vec!["stats export status not written: disk full".to_owned()]
        );
        assert!(
            !ex.tick(&mut d),
            "the attempt is remembered without the file"
        );
    }
}
