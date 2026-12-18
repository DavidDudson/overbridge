//! `overbridge start <repo> <id>... --many`'s scheduling: one start per item, in parallel up to a cap that follows the machine-pressure
//! state, one table of outcomes, and no half-made workspace left by a failure.
//!
//! Pure over [`Deps`], so the tests run it on a virtual clock. The real deps spawn `overbridge start` children and read
//! `<meta>/pressure.json` (see `start::many`).

use std::collections::BTreeSet;

/// The pressure loop's rung that deprioritised workspaces' build trees.
const LEVEL_DEPRIORITISED: u32 = 1;

/// The pressure loop's rung that stopped workspaces.
const LEVEL_STOPPED: u32 = 2;

/// What the machine-pressure loop says, as far as `start --many` cares. The loop itself is not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pressure {
    /// Highest rung of the current episode: 0 none, 1 deprioritised, 2 stopped, 3 killed.
    pub(crate) level: u32,
    /// Passes in a row over a limit.
    pub(crate) hot: u32,
    /// Workspaces the loop has stopped.
    pub(crate) asleep: usize,
}

/// How many starts may run at once: `max` when calm, one while the machine is hot, none (wait) once the loop stopped or killed something.
pub(crate) fn cap_for(max: usize, pressure: &Pressure) -> usize {
    if pressure.level >= LEVEL_STOPPED || pressure.asleep > 0 {
        0
    } else if pressure.level >= LEVEL_DEPRIORITISED || pressure.hot > 0 {
        max.min(1)
    } else {
        max
    }
}

/// How one item ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Started,
    Failed,
    Skipped,
}

impl Status {
    const fn word(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) id: String,
    pub(crate) status: Status,
    /// The workspace `start` printed, when it started.
    pub(crate) workspace: Option<String>,
    /// Why it failed or was skipped; for a refused claim, the line naming the workspace that holds it.
    pub(crate) detail: Option<String>,
    /// A workspace the failed start left behind and cleanup removed.
    pub(crate) cleaned: Option<String>,
}

impl Outcome {
    fn new(id: &str, status: Status, detail: Option<String>) -> Self {
        Self {
            id: id.to_owned(),
            status,
            workspace: None,
            detail,
            cleaned: None,
        }
    }

    fn skipped(id: &str) -> Self {
        Self::new(
            id,
            Status::Skipped,
            Some("machine under pressure; not started".to_owned()),
        )
    }
}

/// What one `overbridge start` child printed and whether it succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartResult {
    pub(crate) success: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// Why the workspace list could not be read or a half-made workspace not removed, in the words the table shows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct WorkspaceFault(pub(crate) String);

/// The children the scheduler starts.
pub(crate) trait Launcher {
    /// Start the child for `id`, item number `at` of the batch. It never fails: a crash is a result with `success` false.
    fn launch(&mut self, at: usize, id: &str);
    /// Wait up to `limit_ms` for a child to end and give every one that has (none when none did). A limit of 0 only collects.
    fn wait(&mut self, limit_ms: u64) -> Vec<(usize, StartResult)>;
}

/// What the scheduler reads of the machine.
pub(crate) trait Machine {
    fn pressure(&self) -> Pressure;
    fn now_ms(&self) -> u64;
    /// Checks waiting for a turn in the check queue now.
    fn queue_waiting(&self) -> usize;
}

/// The workspaces a failed start may leave half made.
pub(crate) trait Roster {
    /// The workspace `start` would name for `id`; none when it cannot be known.
    fn name_of(&mut self, id: &str) -> Option<String>;
    /// Workspace names that exist now.
    fn workspaces(&self) -> Result<BTreeSet<String>, WorkspaceFault>;
    /// Remove a half-made workspace.
    fn remove(&mut self, name: &str) -> Result<(), WorkspaceFault>;
}

/// What the scheduler needs from the world.
pub(crate) trait Deps: Launcher + Machine + Roster {}

impl<World: Launcher + Machine + Roster> Deps for World {}

/// The limits of one batch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Options {
    /// Hard cap on parallel starts.
    pub(crate) max: usize,
    /// How long to wait for the pressure to clear before the rest are skipped; also the longest a deep check queue holds a launch.
    pub(crate) wait_ms: u64,
    /// How long one look at the machine, the gap or the queue sleeps.
    pub(crate) poll_ms: u64,
    /// Least time between two launches, so a batch does not queue every new agent's first checks at once; 0 launches back to back.
    pub(crate) stagger_ms: u64,
    /// Hold a launch while more than this many checks wait in the check queue; 0 never holds.
    pub(crate) max_queue_waiting: usize,
}

/// Words a refusal's line holds when it names the claim it came from.
const CLAIM_MARKS: [&str; 3] = [
    "claimed by workspace",
    "already exists on origin",
    "not found in",
];

/// The prefixes of a line that say nothing but who spoke.
const SPEAKERS: [&str; 2] = ["error:", "overbridge:"];

/// The line that names the claim a refusal came from, else the last line of the output, without its speaker.
pub(crate) fn failure_detail(result: &StartResult) -> String {
    let all = format!("{}\n{}", result.stderr, result.stdout);
    let lines: Vec<&str> = all
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let chosen = lines
        .iter()
        .find(|line| CLAIM_MARKS.iter().any(|mark| line.contains(mark)))
        .or_else(|| lines.last())
        .copied()
        .unwrap_or("start failed with no output");
    let lower = chosen.to_ascii_lowercase();

    SPEAKERS
        .iter()
        .find_map(|speaker| {
            lower
                .starts_with(speaker)
                .then(|| chosen.get(speaker.len()..))
                .flatten()
        })
        .map_or(chosen, |rest| rest.strip_prefix(' ').unwrap_or(rest))
        .to_owned()
}

/// The state of one batch.
struct Batch<'run> {
    ids: &'run [String],
    before: &'run BTreeSet<String>,
    deps: &'run mut dyn Deps,
    options: Options,
    out: Vec<Outcome>,
    running: usize,
    /// Index of the next id to launch.
    next: usize,
    waited_from: Option<u64>,
    last_launch: Option<u64>,
    queue_held_from: Option<u64>,
}

/// Start every id, at most [`cap_for`] at a time (looked at again before each launch, so a machine that turns hot slows the rest and one
/// that stopped or killed something holds them for `wait_ms`, after which they are skipped). A failure never stops the others; the
/// workspace it may have left half-made, if it did not exist `before`, is removed.
pub(crate) fn run_batch(
    ids: &[String],
    before: &BTreeSet<String>,
    deps: &mut dyn Deps,
    options: Options,
) -> Vec<Outcome> {
    let mut batch = Batch {
        ids,
        before,
        deps,
        options,
        out: ids.iter().map(|id| Outcome::skipped(id)).collect(),
        running: 0,
        next: 0,
        waited_from: None,
        last_launch: None,
        queue_held_from: None,
    };

    while batch.next < ids.len() {
        let done = batch.deps.wait(0);

        batch.settle_all(done);

        if !batch.turn() {
            break;
        }
    }

    while batch.running > 0 {
        let done = batch.deps.wait(options.poll_ms);

        batch.settle_all(done);
    }

    batch.out
}

impl Batch<'_> {
    fn settle_all(&mut self, done: Vec<(usize, StartResult)>) {
        for (at, result) in done {
            self.running = self.running.saturating_sub(1);

            let Some(id) = self.ids.get(at) else {
                continue;
            };
            let outcome = self.settle(id, &result);

            if let Some(row) = self.out.get_mut(at) {
                *row = outcome;
            }
        }
    }

    /// One pass of the scheduling loop; false once the rest were skipped.
    fn turn(&mut self) -> bool {
        let cap = self
            .options
            .max
            .min(cap_for(self.options.max, &self.deps.pressure()));

        if self.running < cap {
            self.admit();

            return true;
        }

        if self.running > 0 {
            let done = self.deps.wait(self.options.poll_ms);

            self.settle_all(done);

            return true;
        }

        self.wait_for_pressure()
    }

    /// Launch the next id, or sleep when the stagger gap or a deep check queue says to hold it.
    fn admit(&mut self) {
        self.waited_from = None;
        let now = self.deps.now_ms();
        let gap_left = self.last_launch.map_or(0, |last| {
            last.saturating_add(self.options.stagger_ms)
                .saturating_sub(now)
        });

        // the gap only spaces launches out: it is not a pressure wait, and the first start never pays it
        if gap_left > 0 {
            let done = self.deps.wait(gap_left.min(self.options.poll_ms));

            self.settle_all(done);

            return;
        }

        if self.hold_for_queue() {
            return;
        }
        self.queue_held_from = None;
        self.last_launch = Some(self.deps.now_ms());

        if let Some(id) = self.ids.get(self.next) {
            self.deps.launch(self.next, id);
            self.running = self.running.saturating_add(1);
            self.next = self.next.saturating_add(1);
        }
    }

    /// A deep check queue holds the next launch (never the first), up to `wait_ms`, then the batch goes on: this is courtesy, not a
    /// gate. True when it held.
    fn hold_for_queue(&mut self) -> bool {
        if self.options.max_queue_waiting == 0 || self.last_launch.is_none() {
            return false;
        }
        let waiting = self.deps.queue_waiting();
        let now = self.deps.now_ms();
        let held_from = *self.queue_held_from.get_or_insert(now);

        if waiting <= self.options.max_queue_waiting
            || now.saturating_sub(held_from) >= self.options.wait_ms
        {
            return false;
        }
        let done = self.deps.wait(self.options.poll_ms);

        self.settle_all(done);

        true
    }

    /// Nothing running and the machine says wait: sleep, or skip the rest once `wait_ms` is up (false).
    fn wait_for_pressure(&mut self) -> bool {
        let now = self.deps.now_ms();
        let waited_from = *self.waited_from.get_or_insert(now);

        if now.saturating_sub(waited_from) >= self.options.wait_ms {
            // every row from the next id on is still the skipped row it started as
            return false;
        }
        self.deps.wait(self.options.poll_ms);

        true
    }

    fn settle(&mut self, id: &str, result: &StartResult) -> Outcome {
        if result.success {
            let workspace = result
                .stdout
                .lines()
                .map(str::trim)
                .rfind(|line| !line.is_empty());
            let mut started = Outcome::new(id, Status::Started, None);

            started.workspace = workspace.map(str::to_owned);

            return started;
        }
        let mut outcome = Outcome::new(id, Status::Failed, Some(failure_detail(result)));
        let Some(name) = self.deps.name_of(id) else {
            return outcome;
        };

        // a start that died after creating its workspace (a killed child) must not leave it; one that existed before is not ours
        match self.deps.workspaces() {
            Err(fault) => {
                let said = outcome.detail.take().unwrap_or_default();

                outcome.detail = Some(format!(
                    "{said}; could not check for a half-made workspace: {fault}"
                ));
            }
            Ok(now) if !self.before.contains(&name) && now.contains(&name) => {
                match self.deps.remove(&name) {
                    Ok(()) => outcome.cleaned = Some(name),
                    Err(fault) => {
                        let said = outcome.detail.take().unwrap_or_default();

                        outcome.detail = Some(format!(
                            "{said}; could not remove half-made {name}: {fault}"
                        ));
                    }
                }
            }
            Ok(_now) => {}
        }

        outcome
    }
}

/// The one table `start --many` prints.
pub(crate) fn render(rows: &[Outcome]) -> String {
    let width = rows
        .iter()
        .map(|row| row.id.chars().count())
        .fold(2, usize::max);
    let mut lines: Vec<String> = rows
        .iter()
        .map(|row| {
            let what = if row.status == Status::Started {
                format!("started {}", row.workspace.as_deref().unwrap_or(""))
                    .trim()
                    .to_owned()
            } else {
                let cleaned = row
                    .cleaned
                    .as_ref()
                    .map_or_else(String::new, |name| format!(" (removed half-made {name})"));

                format!(
                    "{}: {}{cleaned}",
                    row.status.word(),
                    row.detail.as_deref().unwrap_or("")
                )
            };

            format!("{:<width$}  {what}", row.id)
        })
        .collect();
    let count = |status: Status| rows.iter().filter(|row| row.status == status).count();

    lines.push(format!(
        "{} started, {} failed, {} skipped",
        count(Status::Started),
        count(Status::Failed),
        count(Status::Skipped)
    ));

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// A virtual clock and children that end a set time after they launched.
    struct Fake {
        now: u64,
        takes_ms: u64,
        children: Vec<(usize, u64, StartResult)>,
        launches: Vec<(String, u64)>,
        peak: usize,
        pressure_of: fn(u64) -> Pressure,
        queue_of: fn(u64) -> usize,
        failing: Vec<&'static str>,
        existing: BTreeSet<String>,
        removable: bool,
        unreadable: bool,
        removed: Vec<String>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                now: 0,
                takes_ms: 100,
                children: Vec::new(),
                launches: Vec::new(),
                peak: 0,
                pressure_of: |_at| Pressure::default(),
                queue_of: |_at| 0,
                failing: Vec::new(),
                existing: BTreeSet::new(),
                removable: true,
                unreadable: false,
                removed: Vec::new(),
            }
        }

        fn ready(&mut self, until: u64) -> Vec<(usize, StartResult)> {
            let (done, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.children)
                .into_iter()
                .partition(|(_at, ready_ms, _result)| *ready_ms <= until);

            self.children = left;

            done.into_iter()
                .map(|(at, _ready_ms, result)| (at, result))
                .collect()
        }
    }

    impl Launcher for Fake {
        fn launch(&mut self, at: usize, id: &str) {
            let success = !self.failing.contains(&id);
            let result = StartResult {
                success,
                stdout: if success {
                    format!("ws-{id}\n")
                } else {
                    String::new()
                },
                stderr: if success {
                    String::new()
                } else {
                    format!("overbridge: {id} broke\n")
                },
            };

            self.launches.push((id.to_owned(), self.now));
            self.children
                .push((at, self.now.saturating_add(self.takes_ms), result));
            self.peak = self.peak.max(self.children.len());
        }

        fn wait(&mut self, limit_ms: u64) -> Vec<(usize, StartResult)> {
            let over = self.ready(self.now);

            if !over.is_empty() || limit_ms == 0 {
                return over;
            }
            let until = self.now.saturating_add(limit_ms);
            let first = self
                .children
                .iter()
                .map(|(_at, ready_ms, _result)| *ready_ms)
                .min()
                .filter(|ready_ms| *ready_ms <= until);

            self.now = first.unwrap_or(until);

            self.ready(self.now)
        }

    }

    impl Machine for Fake {
        fn pressure(&self) -> Pressure {
            (self.pressure_of)(self.now)
        }

        fn now_ms(&self) -> u64 {
            self.now
        }

        fn queue_waiting(&self) -> usize {
            (self.queue_of)(self.now)
        }
    }

    impl Roster for Fake {
        fn name_of(&mut self, id: &str) -> Option<String> {
            Some(format!("ws-{id}"))
        }

        fn workspaces(&self) -> Result<BTreeSet<String>, WorkspaceFault> {
            if self.unreadable {
                return Err(WorkspaceFault("state.json is unreadable".to_owned()));
            }
            Ok(self.existing.clone())
        }

        fn remove(&mut self, name: &str) -> Result<(), WorkspaceFault> {
            if self.removable {
                self.removed.push(name.to_owned());
                Ok(())
            } else {
                Err(WorkspaceFault("it has work".to_owned()))
            }
        }
    }

    fn options() -> Options {
        Options {
            max: 2,
            wait_ms: 3000,
            poll_ms: 1000,
            stagger_ms: 0,
            max_queue_waiting: 0,
        }
    }

    fn ids(count: usize) -> Vec<String> {
        (1..=count).map(|at| at.to_string()).collect()
    }

    fn statuses(rows: &[Outcome]) -> Vec<Status> {
        rows.iter().map(|row| row.status).collect()
    }

    fn launched_at(fake: &Fake) -> Vec<u64> {
        fake.launches.iter().map(|(_id, at)| *at).collect()
    }

    #[test]
    fn starts_every_id_in_order_with_at_most_max_at_once() {
        let mut fake = Fake::new();
        let rows = run_batch(&ids(5), &BTreeSet::new(), &mut fake, options());

        assert_eq!(statuses(&rows), vec![Status::Started; 5]);
        assert_eq!(rows[4].workspace.as_deref(), Some("ws-5"));
        assert_eq!(fake.peak, 2);
        assert_eq!(
            fake.launches
                .iter()
                .map(|(id, _at)| id.as_str())
                .collect::<Vec<_>>(),
            ["1", "2", "3", "4", "5"]
        );
    }

    #[test]
    fn a_hot_machine_runs_one_start_at_a_time() {
        let mut fake = Fake::new();

        fake.pressure_of = |_at| Pressure {
            level: 1,
            hot: 0,
            asleep: 0,
        };
        let rows = run_batch(&ids(3), &BTreeSet::new(), &mut fake, options());

        assert_eq!((statuses(&rows), fake.peak), (vec![Status::Started; 3], 1));
    }

    #[rstest]
    #[case::calm(Pressure { level: 0, hot: 0, asleep: 0 }, 4)]
    #[case::deprioritised(Pressure { level: 1, hot: 0, asleep: 0 }, 1)]
    #[case::passes_over_a_limit(Pressure { level: 0, hot: 2, asleep: 0 }, 1)]
    #[case::stopped(Pressure { level: 2, hot: 0, asleep: 0 }, 0)]
    #[case::killed(Pressure { level: 3, hot: 0, asleep: 0 }, 0)]
    #[case::something_asleep(Pressure { level: 0, hot: 0, asleep: 1 }, 0)]
    fn the_cap_follows_the_pressure(#[case] pressure: Pressure, #[case] cap: usize) {
        assert_eq!(cap_for(4, &pressure), cap);
        assert_eq!(cap_for(1, &pressure), cap.min(1));
    }

    #[test]
    fn a_machine_that_stays_stopped_skips_the_rest_after_the_wait() {
        let mut fake = Fake::new();

        fake.pressure_of = |_at| Pressure {
            level: 2,
            hot: 0,
            asleep: 1,
        };
        let rows = run_batch(&ids(2), &BTreeSet::new(), &mut fake, options());

        assert_eq!(statuses(&rows), vec![Status::Skipped; 2]);
        assert_eq!(
            rows[0].detail.as_deref(),
            Some("machine under pressure; not started")
        );
        assert_eq!((fake.now, fake.launches.len()), (3000, 0));
    }

    #[test]
    fn a_machine_that_calms_in_time_starts_the_rest() {
        let mut fake = Fake::new();

        fake.pressure_of = |at| Pressure {
            level: if at < 2000 { 2 } else { 0 },
            hot: 0,
            asleep: 0,
        };
        let rows = run_batch(&ids(2), &BTreeSet::new(), &mut fake, options());

        assert_eq!(statuses(&rows), vec![Status::Started; 2]);
        assert_eq!(launched_at(&fake), [2000, 2000]);
    }

    #[test]
    fn the_stagger_gap_spaces_launches_but_never_delays_the_first() {
        let mut fake = Fake::new();
        let mut spaced = options();

        spaced.max = 3;
        spaced.stagger_ms = 2500;
        let rows = run_batch(&ids(3), &BTreeSet::new(), &mut fake, spaced);

        assert_eq!(statuses(&rows), vec![Status::Started; 3]);
        assert_eq!(launched_at(&fake), [0, 2500, 5000]);
    }

    #[test]
    fn a_deep_check_queue_holds_a_launch_until_it_drains() {
        let mut fake = Fake::new();
        let mut polite = options();

        fake.queue_of = |at| if at < 2500 { 9 } else { 0 };
        polite.max_queue_waiting = 6;
        polite.wait_ms = 60_000;
        let rows = run_batch(&ids(2), &BTreeSet::new(), &mut fake, polite);

        assert_eq!(statuses(&rows), vec![Status::Started; 2]);
        assert_eq!(launched_at(&fake), [0, 3100]);
    }

    #[test]
    fn a_queue_that_never_drains_slows_the_batch_but_does_not_skip_it() {
        let mut fake = Fake::new();
        let mut polite = options();

        fake.queue_of = |_at| 9;
        polite.max_queue_waiting = 6;
        let rows = run_batch(&ids(2), &BTreeSet::new(), &mut fake, polite);

        assert_eq!(statuses(&rows), vec![Status::Started; 2]);
        assert_eq!(launched_at(&fake), [0, 3100]);
    }

    #[rstest]
    #[case::made_by_the_failed_start(&[], true, Some("ws-1"), "broke")]
    #[case::there_before(&["ws-1"], true, None, "broke")]
    #[case::not_made_at_all(&[], false, None, "broke")]
    fn a_failed_start_removes_only_the_workspace_it_made(
        #[case] before: &[&str],
        #[case] exists_now: bool,
        #[case] cleaned: Option<&str>,
        #[case] detail: &str,
    ) {
        let mut fake = Fake::new();

        fake.failing = vec!["1"];

        if exists_now {
            fake.existing.insert("ws-1".to_owned());
        }
        let before: BTreeSet<String> = before.iter().map(|name| (*name).to_owned()).collect();
        let rows = run_batch(&ids(1), &before, &mut fake, options());

        assert_eq!(rows[0].status, Status::Failed);
        assert_eq!(rows[0].cleaned.as_deref(), cleaned);
        assert_eq!(
            rows[0].detail.as_deref(),
            Some(format!("1 {detail}").as_str())
        );
        assert_eq!(
            fake.removed,
            cleaned.map(str::to_owned).into_iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_unreadable_state_keeps_the_start_failure_and_the_other_rows() {
        let mut fake = Fake::new();

        fake.failing = vec!["1"];
        fake.unreadable = true;
        let rows = run_batch(&ids(2), &BTreeSet::new(), &mut fake, options());

        assert_eq!(statuses(&rows), vec![Status::Failed, Status::Started]);
        assert_eq!(
            rows[0].detail.as_deref(),
            Some("1 broke; could not check for a half-made workspace: state.json is unreadable")
        );
        assert_eq!(fake.removed, Vec::<String>::new());
    }

    #[test]
    fn a_workspace_that_cannot_be_removed_is_reported_on_the_row() {
        let mut fake = Fake::new();

        fake.failing = vec!["1"];
        fake.removable = false;
        fake.existing.insert("ws-1".to_owned());
        let rows = run_batch(&ids(1), &BTreeSet::new(), &mut fake, options());

        assert_eq!(rows[0].cleaned, None);
        assert_eq!(
            rows[0].detail.as_deref(),
            Some("1 broke; could not remove half-made ws-1: it has work")
        );
    }

    #[rstest]
    #[case::claim_line_wins(
        "overbridge: noise\nws-9: claimed by workspace w2\nlast",
        "",
        "ws-9: claimed by workspace w2"
    )]
    #[case::last_line_of_both("first\nError: second", "third", "third")]
    #[case::speaker_stripped("OVERBRIDGE: no", "", "no")]
    #[case::stdout_comes_last("late", "early", "early")]
    #[case::silence("", "", "start failed with no output")]
    fn failure_detail_names_the_claim_or_the_last_line(
        #[case] stderr: &str,
        #[case] stdout: &str,
        #[case] want: &str,
    ) {
        let result = StartResult {
            success: false,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        };

        assert_eq!(failure_detail(&result), want);
    }

    #[test]
    fn the_table_pads_ids_and_counts_each_status() {
        let mut started = Outcome::new("12", Status::Started, None);
        let mut failed = Outcome::new("5", Status::Failed, Some("it broke".to_owned()));

        started.workspace = Some("gh-app-12".to_owned());
        failed.cleaned = Some("gh-app-5".to_owned());
        let rows = [started, failed, Outcome::skipped("7")];

        assert_eq!(
            render(&rows),
            "12  started gh-app-12\n5   failed: it broke (removed half-made gh-app-5)\n7   skipped: machine under pressure; not started\n1 started, 1 failed, 1 skipped"
        );
    }
}
