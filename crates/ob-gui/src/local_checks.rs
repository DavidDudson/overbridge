//! What the header says about a workspace's running and queued checks, local and CI: the running
//! ones by name, how many wait, when all should be done, and the table the local popover draws. No
//! window and no clock: `now` comes in.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::{Finish, Header, HeaderChecks, HeaderJob, JobState, PrState, Token, finish};
use ob_gui_views::{CheckIcon, FetchError, ViewKey};
use ob_proto::gui::checks::CheckOutcome;
use ob_proto::gui::ws_checks::{WsCheck, WsCheckRun, WsChecks};

use crate::fleet::age;

/// Running checks named before the rest are counted.
const NAMED: usize = 3;

const UNKNOWN: &str = "-";

/// What was last read for the shown workspace.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    ws: String,
    read: WsChecks,
}

impl Held {
    pub(crate) fn new(ws: &str) -> Self {
        Self {
            ws: ws.to_owned(),
            read: WsChecks::default(),
        }
    }

    /// True when what is shown changed. A failed read keeps what was shown.
    pub(crate) fn read(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        if !matches!(key, ViewKey::WsChecks(ws) if *ws == self.ws) {
            return false;
        }
        let parsed = body
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|text| {
                serde_json::from_str::<WsChecks>(text).map_err(|error| error.to_string())
            })
            .inspect_err(|why| log::warn!("header checks: {why}"));

        parsed.is_ok_and(|read| {
            let changed = read != self.read;
            self.read = read;

            changed
        })
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.read.checks.is_empty()
    }

    /// None when nothing runs or waits, here or in the CI of an open PR.
    pub(crate) fn strip(&self, header: &Header, now_ms: u64) -> Option<Strip> {
        let local = &self.read.checks;
        let ci: Vec<Vec<HeaderJob>> = open_jobs(header).collect();
        let jobs = || ci.iter().flatten();

        let mut running: Vec<Chip> = local
            .iter()
            .filter(|check| check.running_since_ms.is_some())
            .map(|check| Chip {
                icon: CheckIcon::of(&check.check, crate::providers::PROVIDERS.vocabulary()),
                name: CheckIcon::name(&check.check, crate::providers::PROVIDERS.vocabulary()),
            })
            .chain(
                jobs()
                    .filter(|job| job.state == JobState::Running)
                    .map(|job| Chip {
                        icon: CheckIcon::of_job(
                            &job.name,
                            crate::providers::PROVIDERS.vocabulary(),
                        ),
                        name: format!("CI {}", job.name),
                    }),
            )
            .collect();
        let queued = local
            .iter()
            .filter(|check| check.running_since_ms.is_none())
            .map(drop)
            .chain(
                jobs()
                    .filter(|job| job.state != JobState::Running)
                    .map(drop),
            )
            .count();
        if running.is_empty() && queued == 0 {
            return None;
        }
        let more = running.len().saturating_sub(NAMED);
        running.truncate(NAMED);

        let ends =
            local
                .iter()
                .map(|check| check.done_at_ms)
                .chain(ci.iter().filter_map(|jobs| finish(jobs, now_ms)).map(
                    |finish| match finish {
                        Finish::In(ms) => Some(now_ms.saturating_add(ms)),
                        Finish::Unknown => None,
                    },
                ))
                .chain(unlisted(header).then_some(None));
        let eta = ends
            .collect::<Option<Vec<_>>>()
            .map_or(Eta::Unknown, |ends| match ends.into_iter().max() {
                Some(end) if end > now_ms => Eta::At(end),
                _ => Eta::Due,
            });

        Some(Strip {
            running,
            more,
            queued,
            eta,
            local: !local.is_empty(),
        })
    }

    pub(crate) fn table(&self, now_ms: u64) -> Table {
        Table {
            active: self
                .read
                .checks
                .iter()
                .map(|check| active_row(check, now_ms))
                .collect(),
            recent: self
                .read
                .recent
                .iter()
                .map(|run| recent_row(run, now_ms))
                .collect(),
        }
    }
}

/// Whether an open PR has checks pending that it does not list as jobs.
fn unlisted(header: &Header) -> bool {
    open_checks(header).any(|checks| checks.pending > 0 && checks.jobs.is_empty())
}

fn open_checks(header: &Header) -> impl Iterator<Item = &HeaderChecks> {
    header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter())
        .filter(|pr| !matches!(pr.state, PrState::Merged | PrState::Closed))
        .filter_map(|pr| pr.checks.as_ref())
}

/// The unfinished jobs of each PR that is neither merged nor closed.
fn open_jobs(header: &Header) -> impl Iterator<Item = Vec<HeaderJob>> {
    open_checks(header).map(|checks| {
        checks
            .jobs
            .iter()
            .filter(|job| !job.state.finished())
            .cloned()
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chip {
    pub(crate) icon: CheckIcon,
    pub(crate) name: String,
}

/// When everything running and queued should be done; times are epoch ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Eta {
    At(u64),
    Due,
    Unknown,
}

impl Eta {
    /// A time of day, so it stays true while nothing redraws the header.
    pub(crate) fn words(self, zone: &TimeZone) -> String {
        let at = match self {
            Self::At(at) => i64::try_from(at)
                .ok()
                .and_then(|at| Timestamp::from_millisecond(at).ok()),
            Self::Due => return "ETA due".to_owned(),
            Self::Unknown => None,
        };

        at.map_or_else(
            || "ETA unknown".to_owned(),
            |at| {
                format!(
                    "ETA ~{}",
                    at.to_zoned_datetime(zone.clone()).strftime("%H:%M")
                )
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Strip {
    pub(crate) running: Vec<Chip>,
    pub(crate) more: usize,
    pub(crate) queued: usize,
    pub(crate) eta: Eta,
    /// Whether there is a local table to open.
    pub(crate) local: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) icon: CheckIcon,
    pub(crate) token: Token,
    pub(crate) command: String,
    pub(crate) cells: [String; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) active: Vec<Row>,
    pub(crate) recent: Vec<Row>,
}

pub(crate) const ACTIVE_HEADS: [&str; 4] = ["State", "Queued for", "Starts in", "Done in"];
pub(crate) const RECENT_HEADS: [&str; 4] = ["Result", "Waited", "Took", "Last run"];

const fn token_of(check: &WsCheck) -> Token {
    if check.running_since_ms.is_some() {
        Token::StatusRunning
    } else {
        Token::InkMuted
    }
}

fn span(ms: u64) -> String {
    ob_time::duration::brief_millis(ms)
}

/// Time left until `at`; `~` marks an estimate taken from similar commands.
fn left(at: Option<u64>, similar: bool, now_ms: u64) -> String {
    at.map_or_else(
        || UNKNOWN.to_owned(),
        |at| match at.saturating_sub(now_ms) {
            0 => "due".to_owned(),
            ms if similar => format!("~{}", span(ms)),
            ms => span(ms),
        },
    )
}

fn active_row(check: &WsCheck, now_ms: u64) -> Row {
    let waited_until = check.running_since_ms.unwrap_or(now_ms);
    let state = check.running_since_ms.map_or_else(
        || "queued".to_owned(),
        |since| format!("running {}", span(now_ms.saturating_sub(since))),
    );
    let starts = if check.running_since_ms.is_some() {
        "started".to_owned()
    } else {
        left(check.start_at_ms, false, now_ms)
    };

    Row {
        icon: CheckIcon::of(&check.check, crate::providers::PROVIDERS.vocabulary()),
        token: token_of(check),
        command: check.check.clone(),
        cells: [
            state,
            span(waited_until.saturating_sub(check.queued_at_ms)),
            starts,
            left(check.done_at_ms, check.similar, now_ms),
        ],
    }
}

const fn outcome_of(outcome: CheckOutcome) -> (&'static str, Token) {
    match outcome {
        CheckOutcome::Passed => ("passed", Token::StatusDone),
        CheckOutcome::Failed => ("failed", Token::StatusFailed),
        CheckOutcome::TimedOut => ("timed out", Token::StatusFailed),
        CheckOutcome::Stalled => ("stalled", Token::StatusFailed),
        CheckOutcome::MissingTool => ("no tool", Token::StatusFailed),
        CheckOutcome::Replayed => ("replayed fail", Token::StatusFailed),
        CheckOutcome::NeverRan => ("gave up", Token::StatusAttention),
        CheckOutcome::Killed => ("killed", Token::InkMuted),
        CheckOutcome::Reused => ("reused", Token::InkMuted),
        CheckOutcome::Unknown => ("unknown", Token::InkMuted),
    }
}

fn recent_row(run: &WsCheckRun, now_ms: u64) -> Row {
    let (word, token) = outcome_of(run.outcome);
    let ago = match age(now_ms.saturating_sub(run.ended_at_ms) / 1000).as_str() {
        "now" => "just now".to_owned(),
        age => format!("{age} ago"),
    };

    Row {
        icon: CheckIcon::of(&run.check, crate::providers::PROVIDERS.vocabulary()),
        token,
        command: run.check.clone(),
        cells: [word.to_owned(), span(run.waited_ms), span(run.ran_ms), ago],
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{HeaderPr, HeaderRepo};
    use pretty_assertions::assert_eq;

    use super::*;

    const BODY: &str = include_str!("../../../proto/fixtures/gui/gui-ws-checks.full.json");
    const NOW: u64 = 1_790_000_060_000;

    fn loaded() -> Held {
        let mut held = Held::new("w1");
        assert!(held.read(&ViewKey::WsChecks("w1".to_owned()), &Ok(BODY.to_owned())));

        held
    }

    fn cells(rows: &[Row]) -> Vec<[&str; 4]> {
        rows.iter()
            .map(|row| row.cells.each_ref().map(String::as_str))
            .collect()
    }

    #[test]
    fn the_table_counts_waits_and_estimates_from_now() {
        let table = loaded().table(NOW);

        assert_eq!(
            cells(&table.active),
            [
                ["running 30s", "30s", "started", "1m00s"],
                ["queued", "50s", "1m00s", "~1m40s"],
            ]
        );
        assert_eq!(
            cells(&table.recent),
            [
                ["passed", "12s", "45s", "2m ago"],
                ["failed", "0ms", "8.0s", "17m ago"],
            ]
        );
    }

    fn job(name: &str, state: JobState, expected_ms: Option<u64>) -> HeaderJob {
        HeaderJob {
            name: name.to_owned(),
            workflow: "CI".to_owned(),
            state,
            url: String::new(),
            started_at: Some(NOW),
            completed_at: None,
            needs: Vec::new(),
            expected_ms,
            tail_ms: None,
        }
    }

    fn header(state: PrState, jobs: Vec<HeaderJob>) -> Header {
        Header {
            repos: vec![HeaderRepo {
                prs: vec![HeaderPr {
                    state,
                    checks: Some(HeaderChecks {
                        passed: 0,
                        pending: 0,
                        failing: Vec::new(),
                        jobs,
                    }),
                    ..HeaderPr::default()
                }],
                ..HeaderRepo::default()
            }],
            ..Header::default()
        }
    }

    fn names(strip: &Strip) -> Vec<&str> {
        strip
            .running
            .iter()
            .map(|chip| chip.name.as_str())
            .collect()
    }

    #[test]
    fn an_end_that_has_passed_is_due_and_pending_checks_without_jobs_leave_it_unknown() {
        let done = header(
            PrState::Pending,
            vec![job("test", JobState::Running, Some(0))],
        );
        let mut unlisted = header(PrState::Pending, Vec::new());
        for checks in unlisted.repos[0]
            .prs
            .iter_mut()
            .filter_map(|pr| pr.checks.as_mut())
        {
            checks.pending = 1;
        }
        let cases = [
            (&done, 1_790_003_660_000, Eta::Due),
            (&unlisted, NOW, Eta::Unknown),
        ];

        for (header, now, eta) in cases {
            let strip = loaded().strip(header, now).expect("a strip");
            assert_eq!(strip.eta, eta);
        }
    }

    #[test]
    fn local_and_ci_checks_share_one_strip_that_ends_with_the_last_of_them() {
        let header = header(
            PrState::Pending,
            vec![
                job("lint", JobState::Passed, None),
                job("test", JobState::Running, Some(600_000)),
                job("docs", JobState::Queued, Some(1_000)),
            ],
        );

        let strip = loaded().strip(&header, NOW).expect("a strip");

        assert_eq!(names(&strip), ["Test ob-checks", "CI test"]);
        assert_eq!((strip.queued, strip.more), (2, 0));
        assert_eq!(strip.eta, Eta::At(NOW + 600_000));
    }

    #[test]
    fn an_untimed_job_makes_the_end_unknown_and_extra_names_are_counted() {
        let jobs = ["a", "b", "c", "d"].map(|name| job(name, JobState::Running, None));

        let strip = Held::new("w1")
            .strip(&header(PrState::Pending, jobs.into()), NOW)
            .expect("a strip");

        assert_eq!(names(&strip), ["CI a", "CI b", "CI c"]);
        assert_eq!(
            (strip.more, strip.eta, strip.local),
            (1, Eta::Unknown, false)
        );
    }

    #[test]
    fn a_merged_prs_jobs_and_an_idle_workspace_draw_nothing() {
        let jobs = vec![job("test", JobState::Running, None)];

        assert_eq!(
            Held::new("w1").strip(&header(PrState::Merged, jobs), NOW),
            None
        );
    }

    #[test]
    fn the_end_is_written_as_a_time_of_day() {
        let cases = [
            (Eta::At(NOW), "ETA ~14:14"),
            (Eta::Due, "ETA due"),
            (Eta::Unknown, "ETA unknown"),
        ];

        for (eta, words) in cases {
            assert_eq!(eta.words(&TimeZone::UTC), words);
        }
    }

    #[test]
    fn another_workspaces_reply_and_a_failed_read_change_nothing() {
        let mut held = loaded();

        assert!(!held.read(&ViewKey::WsChecks("w2".to_owned()), &Ok("{}".to_owned())));
        assert!(!held.read(&ViewKey::WsChecks("w1".to_owned()), &Ok("nope".to_owned())));
        assert!(!held.is_empty());
    }
}
