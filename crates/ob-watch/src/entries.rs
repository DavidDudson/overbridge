//! Which PRs the watch holds and how an entry changes (`src/watch.ts`: keys, marks, enrolling, idling, retrying).

use std::collections::{BTreeMap, BTreeSet};

use ob_gh::parse_utc;
use ob_proto::agent::AgentState;
use ob_proto::state::{AgentKind, AgentLaunch, State, WatchEntry, Workspace};

use crate::facts::PrFacts;

/// A failed delivery is retried after this long, so a refused checkout does not retry every tick.
pub const WATCH_RETRY_MS: u64 = 30 * 60_000;

/// The `State.watching` key of a PR.
#[must_use]
pub fn watch_key(slug: &str, pr: u64) -> String {
    format!("{slug}#{pr}")
}

/// The one of `keys` naming `slug#pr`, matched without case, since GitHub and a remote URL may spell the owner differently.
pub fn match_watch_key<'a>(
    keys: impl IntoIterator<Item = &'a String>,
    slug: &str,
    pr: u64,
) -> Option<&'a String> {
    let want = watch_key(slug, pr);
    keys.into_iter().find(|key| key.eq_ignore_ascii_case(&want))
}

/// The `State.watching` key of `slug#pr`.
#[must_use]
pub fn find_watch_key(
    watching: Option<&BTreeMap<String, WatchEntry>>,
    slug: &str,
    pr: u64,
) -> Option<String> {
    watching.and_then(|watching| match_watch_key(watching.keys(), slug, pr).cloned())
}

/// Whether the user paused `entry` from `@prs`: no trigger fires and its workspace is not removed while idle.
#[must_use]
pub const fn is_paused(entry: &WatchEntry) -> bool {
    entry.paused.is_some()
}

/// How a PR on the `@prs` list is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMark {
    /// Triggers fire.
    Watching,
    /// The user paused it.
    Paused,
    /// Nudged as often as allowed and flagged, or the last task was not delivered.
    Stuck,
}

/// Each watched row's mark, by URL.
#[must_use]
pub fn watch_marks(state: &State, rows: &[PrFacts]) -> BTreeMap<String, WatchMark> {
    rows.iter()
        .filter_map(|row| {
            let entry =
                find_watch_key(state.watching.as_ref(), &row.repo, row.number).and_then(|key| {
                    state
                        .watching
                        .as_ref()
                        .and_then(|watching| watching.get(&key))
                })?;
            let key = watch_key(&row.repo, row.number);
            let stuck = state.nudges.iter().flat_map(BTreeMap::values).any(|nudge| {
                nudge.flagged.is_some()
                    && nudge
                        .prs
                        .iter()
                        .flatten()
                        .any(|pr| pr.eq_ignore_ascii_case(&key))
            });
            let mark = if is_paused(entry) {
                WatchMark::Paused
            } else if stuck || entry.failure.is_some() {
                WatchMark::Stuck
            } else {
                WatchMark::Watching
            };
            Some((row.url.clone(), mark))
        })
        .collect()
}

/// Pause or resume watching `slug#pr`, or let enrollment retake a PR `watch rm` opted out; returns what it did.
pub fn toggle_watch(state: &mut State, slug: &str, pr: u64, now_iso: &str) -> String {
    if let Some(key) = find_watch_key(state.watching.as_ref(), slug, pr)
        && let Some(entry) = state
            .watching
            .as_mut()
            .and_then(|watching| watching.get_mut(&key))
    {
        return if is_paused(entry) {
            entry.paused = None;
            format!("watching {key} again")
        } else {
            entry.paused = Some(now_iso.to_owned());
            format!("paused watching {key}")
        };
    }
    let opted_out = state
        .unwatched
        .as_ref()
        .and_then(|keys| match_watch_key(keys, slug, pr).cloned());
    if let Some(key) = opted_out {
        state.unwatched = state.unwatched.take().map(|keys| {
            keys.into_iter()
                .filter(|candidate| *candidate != key)
                .collect()
        });
        return format!("{key} is watched again once its workspace finishes");
    }
    format!(
        "{} is not watched: the watch takes a PR once its workspace finishes with it open",
        watch_key(slug, pr)
    )
}

/// Stop watching `key` in `s`; returns whether it was watched.
pub fn unwatch(state: &mut State, key: &str) -> bool {
    state
        .watching
        .as_mut()
        .is_some_and(|watching| watching.remove(key).is_some())
}

/// Agent states with no turn running and nobody being asked. An unknown state is not one: a busy record goes stale while a
/// long tool runs, so a missing state may be an agent still at work.
#[must_use]
pub const fn is_resting(state: Option<&AgentState>) -> bool {
    matches!(
        state,
        Some(AgentState::Empty | AgentState::Idle | AgentState::Done | AgentState::End)
    )
}

/// Whether a watched workspace whose agent last recorded something at `at_ms` (in `state`) has idled past `idle_minutes`.
#[must_use]
pub fn idle_expired(
    state: Option<&AgentState>,
    at_ms: Option<u64>,
    now_ms: u64,
    idle_minutes: u64,
) -> bool {
    is_resting(state)
        && at_ms.is_some_and(|at| {
            now_ms
                .checked_sub(at)
                .is_some_and(|age| age >= idle_minutes.saturating_mul(60_000))
        })
}

/// What decides whether a workspace is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnrollFacts<'a> {
    /// The agent's state, when its hook last recorded anything.
    pub state: Option<&'a AgentState>,
    /// Every claimed PR is open, and none has merged.
    pub pr_open: bool,
}

/// A workspace is watched once its agent has stopped, everything is pushed and its PR is open. `clean` runs git, so it is read last.
pub fn should_watch(facts: EnrollFacts<'_>, clean: impl FnOnce() -> bool) -> bool {
    facts.state == Some(&AgentState::Done) && facts.pr_open && clean()
}

/// A claim with a PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedClaim {
    /// The registered repo.
    pub repo: String,
    /// The claimed branch.
    pub branch: String,
    /// Its PR.
    pub pr: u64,
}

/// Every claimed repo of `w` with its PR; none for a review environment or the admin workspace.
#[must_use]
pub fn watched_claims(watching: &Workspace) -> Vec<WatchedClaim> {
    // a review environment holds someone else's PR for the user to decide on: nothing may be sent to it or close it
    if watching.review.is_some() || watching.admin.is_some() {
        return Vec::new();
    }
    watching
        .repos
        .iter()
        .filter_map(|(repo, claim)| {
            Some(WatchedClaim {
                repo: repo.clone(),
                branch: claim.branch.clone().filter(|branch| !branch.is_empty())?,
                pr: claim.pr?,
            })
        })
        .collect()
}

/// What a fresh enrollment names; the rest of the entry comes from the old one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fresh {
    /// The registered repo.
    pub repo: String,
    /// GitHub `owner/name`.
    pub slug: String,
    /// The watched branch.
    pub branch: String,
    /// The PR.
    pub pr: u64,
    /// The workspace that holds it.
    pub ws: String,
    /// The PR title.
    pub title: Option<String>,
    /// The agent the workspace runs.
    pub agent: Option<AgentKind>,
    /// How to launch it.
    pub launch: Option<AgentLaunch>,
}

/// The entry `enroll` writes: a new one, or `old` with its notice moved up.
///
/// The notice moves to `read_from_iso`, when the agent's last turn
/// started. Feedback that landed while that turn ran may not have been read, so it still fires.
/// A turn a conflict or CI trigger started never read review comments, so it leaves the notice where it was.
#[must_use]
pub fn enroll_entry(
    old: Option<&WatchEntry>,
    fresh: &Fresh,
    now_iso: &str,
    read_from_iso: &str,
) -> WatchEntry {
    let held_back = old.is_some_and(|old| {
        old.fired_at
            .as_deref()
            .is_some_and(|at| at <= read_from_iso)
            && old.feedback_fired == Some(false)
    });
    let noticed_at = old
        .filter(|old| held_back || old.noticed_at.as_str() > read_from_iso)
        .map_or(read_from_iso, |old| old.noticed_at.as_str());
    let turn_started_at = old
        .and_then(|old| old.turn_started_at.as_deref())
        .filter(|at| *at > read_from_iso)
        .unwrap_or(read_from_iso);

    // a finished workspace is watched as such from here on: its idle workspace may be removed
    let base = old.map(|old| WatchEntry {
        listed: None,
        ..old.clone()
    });
    WatchEntry {
        repo: fresh.repo.clone(),
        slug: fresh.slug.clone(),
        branch: fresh.branch.clone(),
        pr: fresh.pr,
        ws: fresh.ws.clone(),
        title: fresh
            .title
            .clone()
            .or_else(|| base.as_ref().and_then(|base| base.title.clone())),
        agent: fresh
            .agent
            .clone()
            .or_else(|| base.as_ref().and_then(|base| base.agent.clone())),
        launch: fresh
            .launch
            .clone()
            .or_else(|| base.as_ref().and_then(|branch| branch.launch.clone())),
        since: old.map_or_else(|| now_iso.to_owned(), |old| old.since.clone()),
        noticed_at: noticed_at.to_owned(),
        turn_started_at: Some(turn_started_at.to_owned()),
        fired: base.as_ref().and_then(|branch| branch.fired.clone()),
        fired_at: base.as_ref().and_then(|branch| branch.fired_at.clone()),
        fired_for: base.as_ref().and_then(|branch| branch.fired_for.clone()),
        feedback_fired: base.as_ref().and_then(|branch| branch.feedback_fired),
        seen: base.as_ref().and_then(|branch| branch.seen),
        failure: base.as_ref().and_then(|branch| branch.failure.clone()),
        failed_at: base.as_ref().and_then(|branch| branch.failed_at.clone()),
        listed: None,
        paused: base.as_ref().and_then(|branch| branch.paused.clone()),
        extra: base.map_or_default(|branch| branch.extra),
    }
}

/// The branches of the gh stack `branch` sits in, or none when it is in no stack.
pub type LayersOf<'a> = &'a dyn Fn(&str, &str) -> Vec<String>;

/// Whether `entry`'s workspace still holds the watched branch: claims it, or claims another layer of its stack.
pub fn holds_watched_branch(state: &State, entry: &WatchEntry, layers: LayersOf<'_>) -> bool {
    state
        .workspaces
        .get(&entry.ws)
        .and_then(|watching| watching.repos.get(&entry.repo))
        .and_then(|claim| claim.branch.as_deref())
        .is_some_and(|claimed| {
            claimed == entry.branch || layers(&entry.repo, claimed).contains(&entry.branch)
        })
}

/// The workspaces the sidebar lists under Watching: each one a watch entry names that still holds that entry's branch.
pub fn watched_workspaces(state: &State, layers: LayersOf<'_>) -> BTreeSet<String> {
    state
        .watching
        .iter()
        .flat_map(BTreeMap::values)
        .filter(|entry| !is_paused(entry) && holds_watched_branch(state, entry, layers))
        .map(|entry| entry.ws.clone())
        .collect()
}

/// Whether `entry`'s last delivery failed less than [`WATCH_RETRY_MS`] before `now_ms`.
pub fn retry_held(entry: &WatchEntry, now_ms: u64) -> bool {
    entry
        .failed_at
        .as_deref()
        .and_then(parse_utc)
        .is_some_and(|at| {
            now_ms
                .checked_sub(at)
                .is_none_or(|age| age < WATCH_RETRY_MS)
        })
}

/// `entry` after a failed delivery at `now_iso`: the triggers stay unfired, so they fire again once the retry wait ends.
#[must_use]
pub fn mark_failed(entry: &WatchEntry, failure: &str, now_iso: &str) -> WatchEntry {
    WatchEntry {
        failure: Some(failure.to_owned()),
        failed_at: Some(now_iso.to_owned()),
        ..entry.clone()
    }
}

/// Whether a tick may watch an agent that stopped at `stopped_ms`: only stops after the watch first ran (`watch_since_ms`) count.
#[must_use]
pub const fn stopped_since_watch(stopped_ms: Option<u64>, watch_since_ms: Option<u64>) -> bool {
    matches!((stopped_ms, watch_since_ms), (Some(stopped), Some(since)) if stopped >= since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_proto::state::{Claim, WatchFired};
    use pretty_assertions::assert_eq;

    fn entry(ws: &str, pr: u64) -> WatchEntry {
        WatchEntry {
            repo: "r".into(),
            slug: "Owner/R".into(),
            branch: "feat".into(),
            pr,
            ws: ws.into(),
            title: Some("old title".into()),
            agent: None,
            launch: None,
            since: "2026-12-01T00:00:00.000Z".into(),
            noticed_at: "2026-12-10T00:00:00.000Z".into(),
            fired: None,
            fired_at: None,
            fired_for: None,
            feedback_fired: None,
            turn_started_at: None,
            seen: None,
            failure: None,
            failed_at: None,
            listed: Some(true),
            paused: None,
            extra: ob_proto::Extra::new(),
        }
    }

    fn state(entries: &[WatchEntry]) -> State {
        State {
            version: 1,
            workspaces: BTreeMap::new(),
            watching: Some(
                entries
                    .iter()
                    .map(|entry| (watch_key(&entry.slug, entry.pr), entry.clone()))
                    .collect(),
            ),
            watch_at: None,
            watch_pid: None,
            unwatched: None,
            watch_since: None,
            merge_sweep_at: None,
            review_dismissed: None,
            cleanups: None,
            nudges: None,
            main_fix: None,
            extra: ob_proto::Extra::new(),
        }
    }

    fn fresh() -> Fresh {
        Fresh {
            repo: "r".into(),
            slug: "Owner/R".into(),
            branch: "feat".into(),
            pr: 7,
            ws: "w".into(),
            title: None,
            agent: None,
            launch: None,
        }
    }

    #[test]
    fn keys_match_without_case() {
        let state = state(&[entry("w", 7)]);
        assert_eq!(
            find_watch_key(state.watching.as_ref(), "owner/r", 7).as_deref(),
            Some("Owner/R#7")
        );
        assert_eq!(find_watch_key(state.watching.as_ref(), "owner/r", 8), None);
    }

    #[test]
    fn a_failed_delivery_marks_its_row_stuck() {
        let failed = WatchEntry {
            failure: Some("no tab".into()),
            ..entry("w", 7)
        };
        let row: PrFacts = serde_json::from_value(serde_json::json!({
            "repo": "Owner/R", "number": 7, "title": "t", "url": "u"
        }))
        .unwrap();
        assert_eq!(
            watch_marks(&state(&[failed]), &[row]),
            BTreeMap::from([("u".to_owned(), WatchMark::Stuck)])
        );
    }

    #[test]
    fn toggling_pauses_resumes_and_explains() {
        let mut state = state(&[entry("w", 7)]);
        assert_eq!(
            toggle_watch(&mut state, "owner/r", 7, "T"),
            "paused watching Owner/R#7"
        );
        assert_eq!(
            state
                .watching
                .as_ref()
                .and_then(|watching| watching.get("Owner/R#7"))
                .and_then(|entry| entry.paused.clone())
                .as_deref(),
            Some("T")
        );
        assert_eq!(
            toggle_watch(&mut state, "owner/r", 7, "T2"),
            "watching Owner/R#7 again"
        );
        assert_eq!(
            toggle_watch(&mut state, "owner/r", 9, "T"),
            "owner/r#9 is not watched: the watch takes a PR once its workspace finishes with it open"
        );
        state.unwatched = Some(vec!["Owner/R#9".into(), "o/x#1".into()]);
        assert_eq!(
            toggle_watch(&mut state, "owner/r", 9, "T"),
            "Owner/R#9 is watched again once its workspace finishes"
        );
        assert_eq!(state.unwatched, Some(vec!["o/x#1".to_owned()]));
    }

    #[test]
    fn unwatching_reports_whether_it_was_watched() {
        let mut state = state(&[entry("w", 7)]);
        assert!(unwatch(&mut state, "Owner/R#7"));
        assert!(!unwatch(&mut state, "Owner/R#7"));
    }

    #[test]
    fn a_new_entry_starts_at_the_turn_it_read_from() {
        let got = enroll_entry(None, &fresh(), "NOW", "READ");
        assert_eq!(
            (
                got.since.as_str(),
                got.noticed_at.as_str(),
                got.turn_started_at.as_deref()
            ),
            ("NOW", "READ", Some("READ"))
        );
        assert_eq!(got.title, None);
    }

    #[test]
    fn re_enrolling_moves_the_notice_up_but_never_back() {
        let old = entry("w", 7);
        let later = enroll_entry(Some(&old), &fresh(), "NOW", "2026-12-12T00:00:00.000Z");
        assert_eq!(later.noticed_at, "2026-12-12T00:00:00.000Z");
        assert_eq!(later.since, "2026-12-01T00:00:00.000Z");
        assert_eq!(later.listed, None);
        assert_eq!(later.title.as_deref(), Some("old title"));
        let earlier = enroll_entry(Some(&old), &fresh(), "NOW", "2026-12-05T00:00:00.000Z");
        assert_eq!(earlier.noticed_at, "2026-12-10T00:00:00.000Z");
    }

    #[test]
    fn a_turn_a_conflict_started_leaves_the_notice() {
        let old = WatchEntry {
            fired_at: Some("2026-12-11T00:00:00.000Z".into()),
            feedback_fired: Some(false),
            fired: Some(WatchFired {
                ci: None,
                conflict: Some("abc".into()),
                threads: None,
                ci_rearmed: None,
                extra: ob_proto::Extra::new(),
            }),
            ..entry("w", 7)
        };
        let got = enroll_entry(Some(&old), &fresh(), "NOW", "2026-12-12T00:00:00.000Z");
        assert_eq!(got.noticed_at, "2026-12-10T00:00:00.000Z");
        assert_eq!(got.fired, old.fired);
    }

    #[test]
    fn watched_only_when_done_open_and_clean() {
        let facts = EnrollFacts {
            state: Some(&AgentState::Done),
            pr_open: true,
        };
        assert!(should_watch(facts, || true));
        assert!(!should_watch(facts, || false));
        assert!(!should_watch(
            EnrollFacts {
                pr_open: false,
                ..facts
            },
            || panic!("clean must not run")
        ));
        assert!(!should_watch(
            EnrollFacts {
                state: Some(&AgentState::Idle),
                ..facts
            },
            || panic!("clean must not run")
        ));
        assert!(!should_watch(
            EnrollFacts {
                state: None,
                ..facts
            },
            || true
        ));
    }

    #[test]
    fn idle_needs_a_resting_state_and_enough_time() {
        let now = 10 * 60_000;
        assert!(idle_expired(Some(&AgentState::Idle), Some(0), now, 10));
        assert!(!idle_expired(Some(&AgentState::Idle), Some(1), now, 10));
        assert!(!idle_expired(Some(&AgentState::Busy), Some(0), now, 10));
        assert!(!idle_expired(None, Some(0), now, 10));
        assert!(!idle_expired(Some(&AgentState::Idle), None, now, 10));
    }

    #[test]
    fn a_failed_delivery_waits_out_the_retry() {
        let now = parse_utc("2026-12-15T10:30:15Z").unwrap_or(0);
        let mut entry = entry("w", 7);
        assert!(!retry_held(&entry, now));
        entry = mark_failed(&entry, "refused", "2026-12-15T10:10:15Z");
        assert!(retry_held(&entry, now));
        entry.failed_at = Some("2026-12-15T09:30:15Z".into());
        assert!(!retry_held(&entry, now));
    }

    #[test]
    fn only_stops_after_the_watch_began_count() {
        assert!(stopped_since_watch(Some(5), Some(5)));
        assert!(!stopped_since_watch(Some(4), Some(5)));
        assert!(!stopped_since_watch(None, Some(5)));
        assert!(!stopped_since_watch(Some(9), None));
    }

    #[test]
    fn review_and_admin_workspaces_have_no_watched_claims() {
        let claim = Claim {
            branch: Some("feat".into()),
            pr: Some(7),
            rebound_from: None,
            extra: ob_proto::Extra::new(),
        };
        let no_pr = Claim {
            pr: None,
            ..claim.clone()
        };
        let watching = Workspace {
            created: None,
            local_review: None,
            cleanup: None,
            admin: None,
            review: None,
            repos: BTreeMap::from([("a".to_owned(), claim), ("b".to_owned(), no_pr)]),
            removing: None,
            remove_error: None,
            remove_error_at: None,
            remove_failures: None,
            removal_blocked: None,
            marked_for_removal: None,
            iceboxed: None,
            agent: None,
            launch: None,
            zero_comments: None,
            lsp: None,
            tasks: Vec::new(),
            extra: ob_proto::Extra::new(),
        };
        assert_eq!(
            watched_claims(&watching),
            [WatchedClaim {
                repo: "a".into(),
                branch: "feat".into(),
                pr: 7
            }]
        );
    }

    #[test]
    fn a_workspace_holds_the_branch_it_claims_or_another_layer_of_its_stack() {
        let mut state = state(&[entry("w", 7)]);
        let claim = |branch: &str| Claim {
            branch: Some(branch.into()),
            pr: None,
            rebound_from: None,
            extra: ob_proto::Extra::new(),
        };
        let watching = Workspace {
            created: None,
            local_review: None,
            cleanup: None,
            admin: None,
            review: None,
            repos: BTreeMap::from([("r".to_owned(), claim("feat-top"))]),
            removing: None,
            remove_error: None,
            remove_error_at: None,
            remove_failures: None,
            removal_blocked: None,
            marked_for_removal: None,
            iceboxed: None,
            agent: None,
            launch: None,
            zero_comments: None,
            lsp: None,
            tasks: Vec::new(),
            extra: ob_proto::Extra::new(),
        };
        state.workspaces.insert("w".into(), watching);
        let alone = |_: &str, _: &str| Vec::new();
        let stack = |_: &str, _: &str| vec!["feat".to_owned(), "feat-top".to_owned()];
        assert_eq!(watched_workspaces(&state, &alone), BTreeSet::new());
        assert_eq!(
            watched_workspaces(&state, &stack),
            BTreeSet::from(["w".to_owned()])
        );
    }
}
