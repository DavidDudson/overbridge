//! The merged-PR sweep (`src/merge-sweep.ts`): which workspaces whose PRs have all merged are
//! removed, which are held back by unsaved work, and which a cleanup mark finishes.

use std::collections::{BTreeMap, BTreeSet};

use ob_gh::parse_utc;
use ob_proto::state::{CleanupCause, MarkedForRemoval, RemovalBlock, State, Workspace};
use ob_watch::is_due;
use serde::{Deserialize, Serialize};

use crate::common::{PortError, is_orchestration_tab, is_removing};

/// How often the merged-PR sweep runs, across every sidebar together.
pub const MERGE_SWEEP_MS: u64 = 60_000;

/// How long the first failed removal holds the sweep off; each further failure doubles it, up to [`REMOVE_RETRY_MAX_MS`].
pub const REMOVE_RETRY_MS: u64 = 30 * 60_000;
pub const REMOVE_RETRY_MAX_MS: u64 = 24 * 60 * 60_000;

/// What the sweep knows of a workspace's agent session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFacts {
    /// The agent is mid-turn (or waiting on the user, or has tasks running) and has edited files this turn: it is building something,
    /// such as the next layer of a stack. An agent that is watching, or tidying up after the merge, has edited nothing.
    #[serde(default)]
    pub working: bool,
}

/// What the merged-PR sweep does with one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Not every PR has merged, or the workspace is not the sweep's to remove.
    Keep,
    /// Every PR merged, but a repo holds uncommitted changes, a stash, or a HEAD other than its PR's head.
    MergedUnsaved,
    /// Every PR merged and nothing is unsaved: remove it, stopping a busy agent.
    Remove,
}

/// Whether a recorded removal failure still holds the sweep off; an error with no time (an older build's) never does.
#[must_use]
pub fn error_holds(workspace: &Workspace, now: u64) -> bool {
    let (Some(_), Some(at)) = (&workspace.remove_error, &workspace.remove_error_at) else {
        return false;
    };
    let doublings = workspace.remove_failures.unwrap_or(1).saturating_sub(1);
    let hold = REMOVE_RETRY_MS
        .saturating_mul(2_u64.saturating_pow(u32::try_from(doublings).unwrap_or(u32::MAX)))
        .min(REMOVE_RETRY_MAX_MS);
    parse_utc(at).is_some_and(|at| now.saturating_sub(at) < hold)
}

fn claims(workspace: &Workspace) -> impl Iterator<Item = &ob_proto::state::Claim> {
    workspace.repos.values().filter(|claim| {
        claim
            .branch
            .as_deref()
            .is_some_and(|branch| !branch.is_empty())
    })
}

/// The workspace holds one claim (a stack's layers share it); a workspace on several repos' branches is left to the user.
#[must_use]
pub fn single_claim(workspace: &Workspace) -> bool {
    claims(workspace).count() == 1
}

/// Every claimed branch has a PR, so the network check is worth making.
#[must_use]
pub fn every_claim_has_pr(workspace: &Workspace) -> bool {
    let mut claimed = claims(workspace).peekable();
    claimed.peek().is_some() && claimed.all(|claim| claim.pr.is_some())
}

/// What `verdict_for` reads of one workspace.
#[derive(Debug, Clone, Copy)]
pub struct VerdictInput<'a> {
    pub ws: &'a str,
    pub workspace: &'a Workspace,
    /// Whether every claimed PR merged (`TopCache.merged` is set).
    pub merged: bool,
    pub now: u64,
    pub open_proposals: u64,
    /// The agent session; a workspace whose agent is active is kept.
    pub agent: AgentFacts,
}

/// Decide one workspace.
///
/// Orchestration tabs, multi-claim workspaces, iceboxed ones, ones being removed and ones whose last removal
/// failed within its backoff are kept, and so is one whose agent is building something (mid-turn with edits this turn): a stack's next
/// layer may be under way. An agent that is only watching or tidying up after the merge does not hold it back. `clean` is asked only once every PR has merged.
///
/// # Errors
///
/// Returns the [`PortError`] of `clean` when git cannot be read.
pub fn verdict_for(
    input: &VerdictInput<'_>,
    alive: impl FnOnce(u64) -> bool,
    clean: impl FnOnce() -> Result<bool, PortError>,
) -> Result<Verdict, PortError> {
    let workspace = input.workspace;
    let kept = is_orchestration_tab(input.ws)
        || workspace.iceboxed.is_some()
        || is_removing(workspace, input.now, alive)
        || error_holds(workspace, input.now)
        || !single_claim(workspace)
        || !input.merged
        || input.open_proposals > 0
        || input.agent.working;
    if kept {
        return Ok(Verdict::Keep);
    }
    Ok(if clean()? {
        Verdict::Remove
    } else {
        Verdict::MergedUnsaved
    })
}

/// A workspace no sweep may touch: an orchestration tab, a review environment, an admin or iceboxed workspace, one being removed.
fn off_limits(ws: &str, workspace: &Workspace, now: u64, alive: &impl Fn(u64) -> bool) -> bool {
    is_orchestration_tab(ws)
        || workspace.review.is_some()
        || workspace.admin.is_some()
        || workspace.iceboxed.is_some()
        || is_removing(workspace, now, alive)
}

/// The workspaces a sweep checks: one claim, with a PR, and none is being removed.
pub fn sweep_candidates(state: &State, now: u64, alive: &impl Fn(u64) -> bool) -> Vec<String> {
    state
        .workspaces
        .iter()
        .filter(|(ws, workspace)| {
            !off_limits(ws, workspace, now, alive)
                && single_claim(workspace)
                && every_claim_has_pr(workspace)
        })
        .map(|(ws, _)| ws.clone())
        .collect()
}

/// Workspaces with no PR to read whose agent marked them ready for cleanup (`overbridge cleanup mark`).
///
/// A task that filed tickets,
/// a spike that came to nothing. They have no merge to wait for, so the mark is what finishes them. A workspace whose claims all
/// have PRs is the PR check's.
pub fn marked_candidates(state: &State, now: u64, alive: &impl Fn(u64) -> bool) -> Vec<String> {
    state
        .workspaces
        .iter()
        .filter(|(ws, workspace)| {
            workspace.cleanup.is_some()
                && !off_limits(ws, workspace, now, alive)
                && !every_claim_has_pr(workspace)
        })
        .map(|(ws, _)| ws.clone())
        .collect()
}

/// Candidates whose cache is old enough for the sweep to refresh; `cache_at` is the time of a workspace's top cache.
pub fn stale_candidates(
    state: &State,
    now: u64,
    alive: &impl Fn(u64) -> bool,
    cache_at: impl Fn(&str) -> Option<u64>,
) -> Vec<String> {
    sweep_candidates(state, now, alive)
        .into_iter()
        .filter(|ws| is_due(cache_at(ws), now, MERGE_SWEEP_MS))
        .collect()
}

/// What the sweep reads of the world, one workspace at a time. A failed read keeps that workspace.
pub trait SweepFacts: AgentSource {
    /// When the workspace's top cache was written.
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when the cache cannot be read.
    fn cache_at(&self, ws: &str) -> Result<Option<u64>, PortError>;
    /// Whether every claimed PR has merged (the cache, after any refresh).
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when the cache cannot be read.
    fn merged(&self, ws: &str) -> Result<bool, PortError>;
    /// Whether git holds no unsaved work: nothing uncommitted, no stash, each HEAD its PR's head.
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when git cannot be read.
    fn clean(&self, ws: &str) -> Result<bool, PortError>;
    /// Whether a marked workspace may go: the mark is live and git holds nothing unsaved.
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when the mark or git cannot be read.
    fn rm_ok(&self, ws: &str) -> Result<bool, PortError>;
    /// Proposals still waiting on the user.
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when the proposals cannot be counted.
    fn open_proposals(&self, ws: &str) -> Result<u64, PortError>;
}

/// Where the sweep reads a workspace's agent session.
pub trait AgentSource {
    /// The workspace's agent session.
    ///
    /// # Errors
    ///
    /// Returns [`PortError`] when the agent record cannot be read.
    fn agent(&self, ws: &str) -> Result<AgentFacts, PortError>;
}

/// Refreshes a workspace's top cache (GraphQL, or REST when it is limited).
pub trait Refresh {
    fn refresh(&mut self, ws: &str);
}

/// One workspace to start removing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Removal {
    pub ws: String,
    pub cause: CleanupCause,
}

/// What a sweep decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepOutcome {
    /// The single-claim workspaces with a PR.
    pub verdicts: BTreeMap<String, Verdict>,
    /// The workspaces a cleanup mark finishes.
    pub marked: BTreeMap<String, Verdict>,
    /// Log lines for the checks that failed, whose workspaces were kept.
    pub faults: Vec<String>,
    /// The workspaces whose check failed: a mark they hold stays as it is.
    pub faulted: BTreeSet<String>,
    /// Marked ones first (`CleanupCause::Cleanup`), then merged ones (`CleanupCause::Merged`). The caller applies
    /// [`record_blocks`] to `verdicts` under the state lock and resolves blocked workspaces before it starts these.
    pub removals: Vec<Removal>,
}

impl SweepOutcome {
    /// Every checked workspace's verdict.
    #[must_use]
    pub fn all(&self) -> BTreeMap<String, Verdict> {
        self.verdicts
            .iter()
            .chain(&self.marked)
            .map(|(ws, verdict)| (ws.clone(), *verdict))
            .collect()
    }
}

/// What a merged-PR check reads and refreshes through.
struct Probe<'a, F, R> {
    facts: &'a F,
    refresher: &'a mut R,
}

fn check_one<F: SweepFacts, R: Refresh>(
    ws: &str,
    state: &State,
    now: u64,
    alive: &impl Fn(u64) -> bool,
    probe: &mut Probe<'_, F, R>,
) -> Result<Verdict, PortError> {
    let facts = probe.facts;
    if is_due(facts.cache_at(ws)?, now, MERGE_SWEEP_MS) {
        probe.refresher.refresh(ws);
    }
    let Some(workspace) = state.workspaces.get(ws) else {
        return Ok(Verdict::Keep);
    };
    let input = VerdictInput {
        ws,
        workspace,
        merged: facts.merged(ws)?,
        now,
        open_proposals: facts.open_proposals(ws)?,
        agent: facts.agent(ws)?,
    };
    verdict_for(&input, alive, || facts.clean(ws))
}

/// A marked workspace goes once the mark is live (no commit, push or PR since), git holds nothing unsaved and its agent is not building
/// something; a failed removal's backoff applies.
fn check_marked(
    ws: &str,
    state: &State,
    now: u64,
    facts: &impl SweepFacts,
) -> Result<Verdict, PortError> {
    let Some(workspace) = state.workspaces.get(ws) else {
        return Ok(Verdict::Keep);
    };
    if error_holds(workspace, now) {
        return Ok(Verdict::Keep);
    }
    Ok(if !facts.agent(ws)?.working && facts.rm_ok(ws)? {
        Verdict::Remove
    } else {
        Verdict::Keep
    })
}

/// `overbridge top sweep`.
///
/// Refresh every single-claim workspace with a PR whose cache is old, decide each workspace, and list the
/// removals. A check that fails keeps its workspace, so one bad read never removes anything.
pub fn sweep_merged(
    state: &State,
    now: u64,
    alive: &impl Fn(u64) -> bool,
    facts: &impl SweepFacts,
    refresher: &mut impl Refresh,
) -> SweepOutcome {
    let mut faults = Vec::new();
    let mut faulted = BTreeSet::new();
    let mut probe = Probe { facts, refresher };
    let verdicts: BTreeMap<String, Verdict> = sweep_candidates(state, now, alive)
        .into_iter()
        .map(|ws| {
            let verdict = check_one(&ws, state, now, alive, &mut probe).unwrap_or_else(|err| {
                faults.push(format!("{ws}: merged-PR check failed: {err}"));
                faulted.insert(ws.clone());
                Verdict::Keep
            });
            (ws, verdict)
        })
        .collect();
    let marked: BTreeMap<String, Verdict> = marked_candidates(state, now, alive)
        .into_iter()
        .map(|ws| {
            let verdict = check_marked(&ws, state, now, facts).unwrap_or_else(|err| {
                faults.push(format!("{ws}: cleanup-mark check failed: {err}"));
                faulted.insert(ws.clone());
                Verdict::Keep
            });
            (ws, verdict)
        })
        .collect();
    let removals = removal_list(&marked, CleanupCause::Cleanup)
        .chain(removal_list(&verdicts, CleanupCause::Merged))
        .collect();
    SweepOutcome {
        verdicts,
        marked,
        faults,
        faulted,
        removals,
    }
}

fn removal_list(
    verdicts: &BTreeMap<String, Verdict>,
    cause: CleanupCause,
) -> impl Iterator<Item = Removal> + '_ {
    verdicts
        .iter()
        .filter(|(_, verdict)| **verdict == Verdict::Remove)
        .map(move |(ws, _)| Removal {
            ws: ws.clone(),
            cause: cause.clone(),
        })
}

/// Set or clear each workspace's "merged · unsaved work" mark from the sweep's verdicts; true when a mark changed, so the caller
/// writes state only then. A workspace with no verdict has its mark cleared.
pub fn record_blocks(state: &mut State, verdicts: &BTreeMap<String, Verdict>) -> bool {
    let wanted = |ws: &str| {
        (verdicts.get(ws) == Some(&Verdict::MergedUnsaved)).then_some(RemovalBlock::MergedUnsaved)
    };
    let mut changed = false;
    for (ws, workspace) in &mut state.workspaces {
        let want = wanted(ws);
        if workspace.removal_blocked != want {
            workspace.removal_blocked = want;
            changed = true;
        }
    }
    changed
}

/// Persist each removal as the workspace's `markedForRemoval`.
///
/// The mark of every workspace the sweep no longer lists (it moved, gained work, was re-bound or iceboxed) is dropped. `heads` holds each removal's repo HEADs; a
/// removal without them, and a workspace in `kept` (a failed fact read), keep the mark they have. True when a mark changed.
pub fn record_marks(
    state: &mut State,
    removals: &[Removal],
    heads: &BTreeMap<String, BTreeMap<String, String>>,
    kept: &BTreeSet<String>,
    at: &str,
) -> bool {
    let mut changed = false;
    for (ws, workspace) in &mut state.workspaces {
        let off = is_orchestration_tab(ws)
            || workspace.iceboxed.is_some()
            || workspace.review.is_some()
            || workspace.admin.is_some();
        let removal = removals.iter().find(|removal| removal.ws == *ws);
        let want = match (off, removal) {
            (false, Some(removal)) => match heads.get(ws) {
                Some(found) => Some(MarkedForRemoval {
                    cause: removal.cause.clone(),
                    heads: found.clone(),
                    at: workspace
                        .marked_for_removal
                        .as_ref()
                        .filter(|old| old.cause == removal.cause && old.heads == *found)
                        .map_or_else(|| at.to_owned(), |old| old.at.clone()),
                    extra: ob_proto::extra::Extra::new(),
                }),
                None => continue,
            },
            _ if kept.contains(ws) && !off => continue,
            _ => None,
        };
        if workspace.marked_for_removal != want {
            workspace.marked_for_removal = want;
            changed = true;
        }
    }
    changed
}

/// Take this interval's merged-PR sweep, so one sidebar runs it and the others skip. Run it under the state lock.
pub fn claim_sweep(state: &mut State, now: u64, interval_ms: u64) -> bool {
    if !is_due(state.merge_sweep_at, now, interval_ms) {
        return false;
    }
    state.merge_sweep_at = Some(now);
    true
}

#[cfg(test)]
pub(crate) mod tests_support {
    use ob_proto::state::{Claim, Workspace};
    use serde_json::json;
    use std::collections::BTreeMap;

    pub(crate) fn workspace(repos: BTreeMap<String, Claim>) -> Workspace {
        let mut workspace: Workspace =
            serde_json::from_value(json!({ "created": "now", "repos": {} })).expect("a workspace");
        workspace.repos = repos;
        workspace
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    const NOW: u64 = 1_800_000_000_000;

    fn ws(value: Value) -> Workspace {
        let mut base =
            json!({ "created": "now", "repos": { "app": { "branch": "feat/1", "pr": 1 } } });
        if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), value) {
            base.extend(extra);
        }
        serde_json::from_value(base).expect("a workspace")
    }

    fn iso(at_ms: u64) -> String {
        let secs = at_ms / 1000;
        let (days, rem) = (secs / 86_400, secs % 86_400);
        let (hour, minute, second, millis) = (rem / 3600, rem % 3600 / 60, rem % 60, at_ms % 1000);
        let shifted = i64::try_from(days).expect("days").saturating_add(719_468);
        let era = shifted.div_euclid(146_097);
        let day_of_era = shifted.rem_euclid(146_097);
        let year_of_era = day_of_era
            .saturating_sub(day_of_era / 1460)
            .saturating_add(day_of_era / 36_524)
            .saturating_sub(day_of_era / 146_096)
            / 365;
        let year_days = year_of_era
            .saturating_mul(365)
            .saturating_add(year_of_era / 4)
            .saturating_sub(year_of_era / 100);
        let day_of_year = day_of_era.saturating_sub(year_days);
        let month_index = day_of_year.saturating_mul(5).saturating_add(2) / 153;
        let month_days = month_index.saturating_mul(153).saturating_add(2) / 5;
        let day = day_of_year.saturating_sub(month_days).saturating_add(1);
        let month = if month_index < 10 {
            month_index.saturating_add(3)
        } else {
            month_index.saturating_sub(9)
        };
        let year = year_of_era
            .saturating_add(era.saturating_mul(400))
            .saturating_add(i64::from(month <= 2));
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    }

    fn run_verdict(input: &VerdictInput<'_>, clean: bool) -> Verdict {
        verdict_for(input, |_| false, || Ok(clean)).expect("a verdict")
    }

    /// The verdict for a workspace whose tree is clean.
    fn verdict(workspace: &Workspace, name: &str, merged: bool, proposals: u64) -> Verdict {
        let input = VerdictInput {
            ws: name,
            workspace,
            merged,
            now: NOW,
            open_proposals: proposals,
            agent: AgentFacts::default(),
        };
        run_verdict(&input, true)
    }

    /// The verdict for a merged workspace whose tree holds unsaved work.
    fn dirty_verdict(workspace: &Workspace, name: &str) -> Verdict {
        let input = VerdictInput {
            ws: name,
            workspace,
            merged: true,
            now: NOW,
            open_proposals: 0,
            agent: AgentFacts::default(),
        };
        run_verdict(&input, false)
    }

    #[test]
    fn a_merged_clean_workspace_goes() {
        assert_eq!(verdict(&ws(json!({})), "w1", true, 0), Verdict::Remove);
    }

    #[test]
    fn unsaved_work_is_marked_not_removed() {
        assert_eq!(dirty_verdict(&ws(json!({})), "w1"), Verdict::MergedUnsaved);
    }

    #[rstest]
    #[case::unmerged("w1", false, 0)]
    #[case::open_proposals("w1", true, 1)]
    #[case::orchestration_tab("@root", true, 0)]
    fn kept(#[case] name: &str, #[case] merged: bool, #[case] proposals: u64) {
        assert_eq!(
            verdict(&ws(json!({})), name, merged, proposals),
            Verdict::Keep
        );
    }

    #[rstest]
    #[case::released_repo_is_no_claim(json!({ "app": { "branch": "feat/1", "pr": 1 }, "lib": {} }), Verdict::Remove)]
    #[case::empty_branch_is_no_claim(json!({ "app": { "branch": "feat/1", "pr": 1 }, "lib": { "branch": "" } }), Verdict::Remove)]
    #[case::no_claim(json!({}), Verdict::Keep)]
    #[case::two_claims(json!({ "app": { "branch": "feat/1", "pr": 1 }, "lib": { "branch": "feat/2", "pr": 2 } }), Verdict::Keep)]
    fn claims_counted(#[case] repos: Value, #[case] want: Verdict) {
        assert_eq!(verdict(&ws(json!({ "repos": repos })), "w1", true, 0), want);
    }

    #[rstest]
    #[case::iceboxed(json!({ "iceboxed": { "since": "x" } }))]
    #[case::removing(json!({ "removing": { "since": "2027-01-15T08:00:00Z", "pid": 9 } }))]
    fn skipped_workspaces_are_kept(#[case] over: Value) {
        let workspace = ws(over);
        let input = VerdictInput {
            ws: "w1",
            workspace: &workspace,
            merged: true,
            now: NOW,
            open_proposals: 0,
            agent: AgentFacts::default(),
        };
        assert_eq!(
            verdict_for(&input, |_| true, || Ok(true)).expect("a verdict"),
            Verdict::Keep
        );
    }

    #[rstest]
    #[case::inside_first_window(REMOVE_RETRY_MS - 1, Some(1), Verdict::Keep)]
    #[case::at_first_window(REMOVE_RETRY_MS, Some(1), Verdict::Remove)]
    #[case::second_failure_doubles(REMOVE_RETRY_MS, Some(2), Verdict::Keep)]
    #[case::second_failure_window(2 * REMOVE_RETRY_MS, Some(2), Verdict::Remove)]
    #[case::unset_count_is_one(REMOVE_RETRY_MS - 1, None, Verdict::Keep)]
    #[case::capped_inside(REMOVE_RETRY_MAX_MS - 1, Some(50), Verdict::Keep)]
    #[case::capped_at(REMOVE_RETRY_MAX_MS, Some(50), Verdict::Remove)]
    #[case::huge_count_does_not_overflow(REMOVE_RETRY_MAX_MS - 1, Some(u64::MAX), Verdict::Keep)]
    fn removal_backoff(#[case] ago: u64, #[case] failures: Option<u64>, #[case] want: Verdict) {
        let workspace = ws(
            json!({ "removeError": "boom", "removeErrorAt": iso(NOW.saturating_sub(ago)), "removeFailures": failures }),
        );
        assert_eq!(verdict(&workspace, "w1", true, 0), want);
    }

    #[test]
    fn an_error_with_no_time_never_holds() {
        assert_eq!(
            verdict(&ws(json!({ "removeError": "boom" })), "w1", true, 0),
            Verdict::Remove
        );
    }

    #[rstest]
    #[case::building(AgentFacts { working: true }, true)]
    #[case::watching_or_tidying(AgentFacts { working: false }, false)]
    fn only_an_agent_building_something_keeps_a_merged_clean_workspace(
        #[case] agent: AgentFacts,
        #[case] kept: bool,
    ) {
        let workspace = ws(json!({}));
        let input = VerdictInput {
            ws: "w1",
            workspace: &workspace,
            merged: true,
            now: NOW,
            open_proposals: 0,
            agent,
        };
        let want = if kept { Verdict::Keep } else { Verdict::Remove };
        assert_eq!(
            verdict_for(&input, |_| false, || Ok(true)).expect("a verdict"),
            want
        );
    }

    #[test]
    fn a_failed_clean_check_is_an_error_not_a_removal() {
        let workspace = ws(json!({}));
        let input = VerdictInput {
            ws: "w1",
            workspace: &workspace,
            merged: true,
            now: NOW,
            open_proposals: 0,
            agent: AgentFacts::default(),
        };
        assert_eq!(
            verdict_for(&input, |_| false, || Err(PortError::new("git failed"))),
            Err(PortError::new("git failed"))
        );
    }

    #[rstest]
    #[case::no_claim(json!({}), false)]
    #[case::branch_without_pr(json!({ "a": { "branch": "x" } }), false)]
    #[case::one_without(json!({ "a": { "branch": "x", "pr": 1 }, "b": { "branch": "y" } }), false)]
    #[case::all_with(json!({ "a": { "branch": "x", "pr": 1 } }), true)]
    #[case::released_ignored(json!({ "a": { "branch": "x", "pr": 1 }, "b": {} }), true)]
    fn claims_have_prs(#[case] repos: Value, #[case] want: bool) {
        assert_eq!(every_claim_has_pr(&ws(json!({ "repos": repos }))), want);
    }

    fn state(workspaces: &Value) -> State {
        serde_json::from_value(json!({ "version": 1, "workspaces": workspaces })).expect("a state")
    }

    fn workspaces() -> Value {
        let workspace = |extra: Value| {
            let mut value =
                json!({ "created": "now", "repos": { "app": { "branch": "b", "pr": 1 } } });
            if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
                base.extend(extra.clone());
            }
            value
        };
        json!({
            "@root": workspace(json!({})),
            "admin": workspace(json!({ "admin": { "since": "x" } })),
            "frozen": workspace(json!({ "iceboxed": { "since": "x" } })),
            "review-app-1": workspace(json!({ "review": { "slug": "o/r", "pr": 1, "status": "ready", "since": "x" } })),
            "going": workspace(json!({ "removing": { "since": "2027-01-15T08:00:00Z", "pid": 9 } })),
            "two": workspace(json!({ "repos": { "a": { "branch": "b", "pr": 1 }, "b": { "branch": "c", "pr": 2 } } })),
            "plain": workspace(json!({})),
            "task": workspace(json!({ "repos": { "app": { "branch": "task/x" } }, "cleanup": { "reason": "r", "at": "x", "heads": {} } })),
            "task-admin": workspace(json!({ "repos": { "app": { "branch": "task/x" } }, "cleanup": { "reason": "r", "at": "x", "heads": {} }, "admin": { "since": "x" } })),
            "task-frozen": workspace(json!({ "repos": { "app": { "branch": "task/x" } }, "cleanup": { "reason": "r", "at": "x", "heads": {} }, "iceboxed": { "since": "x" } })),
            "task-review": workspace(json!({ "repos": { "app": { "branch": "task/x" } }, "cleanup": { "reason": "r", "at": "x", "heads": {} }, "review": { "slug": "o/r", "pr": 1, "status": "ready", "since": "x" } })),
            "pr-marked": workspace(json!({ "cleanup": { "reason": "r", "at": "x", "heads": {} } })),
        })
    }

    #[test]
    fn candidates_skip_every_workspace_a_sweep_must_not_touch() {
        let snap = state(&workspaces());
        let alive = |_: u64| true;
        assert_eq!(
            sweep_candidates(&snap, NOW, &alive),
            vec!["plain", "pr-marked"]
        );
        assert_eq!(marked_candidates(&snap, NOW, &alive), vec!["task"]);
    }

    #[test]
    fn stale_candidates_are_those_with_an_old_cache() {
        let snap = state(&workspaces());
        let at = |ws: &str| (ws == "plain").then_some(NOW - MERGE_SWEEP_MS);
        assert_eq!(
            stale_candidates(&snap, NOW, &|_| true, at),
            vec!["plain", "pr-marked"]
        );
        assert_eq!(
            stale_candidates(&snap, NOW, &|_| true, |_| Some(NOW)),
            Vec::<String>::new()
        );
    }

    struct Fixed {
        merged: bool,
        clean: bool,
        rm_ok: bool,
        agent: AgentFacts,
    }

    impl AgentSource for Fixed {
        fn agent(&self, _: &str) -> Result<AgentFacts, PortError> {
            Ok(self.agent)
        }
    }

    impl SweepFacts for Fixed {
        fn cache_at(&self, _: &str) -> Result<Option<u64>, PortError> {
            Ok(Some(NOW))
        }
        fn merged(&self, _: &str) -> Result<bool, PortError> {
            Ok(self.merged)
        }
        fn clean(&self, _: &str) -> Result<bool, PortError> {
            Ok(self.clean)
        }
        fn rm_ok(&self, _: &str) -> Result<bool, PortError> {
            Ok(self.rm_ok)
        }
        fn open_proposals(&self, _: &str) -> Result<u64, PortError> {
            Ok(0)
        }
    }

    struct Failing;

    impl AgentSource for Failing {
        fn agent(&self, _: &str) -> Result<AgentFacts, PortError> {
            Ok(AgentFacts::default())
        }
    }

    impl SweepFacts for Failing {
        fn cache_at(&self, _: &str) -> Result<Option<u64>, PortError> {
            Ok(Some(NOW))
        }
        fn merged(&self, _: &str) -> Result<bool, PortError> {
            Err(PortError::new("no cache"))
        }
        fn clean(&self, _: &str) -> Result<bool, PortError> {
            Err(PortError::new("git"))
        }
        fn rm_ok(&self, _: &str) -> Result<bool, PortError> {
            Err(PortError::new("git"))
        }
        fn open_proposals(&self, _: &str) -> Result<u64, PortError> {
            Ok(0)
        }
    }

    #[derive(Default)]
    struct Refreshed(Vec<String>);

    impl Refresh for Refreshed {
        fn refresh(&mut self, ws: &str) {
            self.0.push(ws.to_owned());
        }
    }

    #[test]
    fn marked_workspaces_go_first_then_merged_ones() {
        let snap = state(&workspaces());
        let out = sweep_merged(
            &snap,
            NOW,
            &|_| true,
            &Fixed {
                merged: true,
                clean: true,
                rm_ok: true,
                agent: AgentFacts::default(),
            },
            &mut Refreshed::default(),
        );
        let removals: Vec<_> = out
            .removals
            .iter()
            .map(|refreshed| (refreshed.ws.as_str(), refreshed.cause.as_str()))
            .collect();
        assert_eq!(
            removals,
            vec![
                ("task", "cleanup"),
                ("plain", "merged"),
                ("pr-marked", "merged")
            ]
        );
    }

    #[test]
    fn unsaved_work_removes_nothing_and_is_marked() {
        let snap = state(&workspaces());
        let out = sweep_merged(
            &snap,
            NOW,
            &|_| true,
            &Fixed {
                merged: true,
                clean: false,
                rm_ok: false,
                agent: AgentFacts::default(),
            },
            &mut Refreshed::default(),
        );
        assert_eq!(out.verdicts["plain"], Verdict::MergedUnsaved);
        assert_eq!(out.marked["task"], Verdict::Keep);
        assert_eq!(out.removals, vec![]);
    }

    #[test]
    fn a_working_agent_keeps_its_marked_workspace() {
        let snap = state(&workspaces());
        let out = sweep_merged(
            &snap,
            NOW,
            &|_| true,
            &Fixed {
                merged: true,
                clean: true,
                rm_ok: true,
                agent: AgentFacts { working: true },
            },
            &mut Refreshed::default(),
        );
        assert_eq!(out.marked["task"], Verdict::Keep);
    }

    #[test]
    fn a_failed_read_keeps_every_workspace() {
        let snap = state(&workspaces());
        let out = sweep_merged(&snap, NOW, &|_| true, &Failing, &mut Refreshed::default());
        assert_eq!(
            out.all().values().copied().collect::<Vec<_>>(),
            vec![Verdict::Keep; 3]
        );
        assert_eq!(out.removals, vec![]);
        assert_eq!(
            out.faults,
            vec![
                "plain: merged-PR check failed: no cache",
                "pr-marked: merged-PR check failed: no cache",
                "task: cleanup-mark check failed: git"
            ]
        );
    }

    struct Old;
    impl AgentSource for Old {
        fn agent(&self, _: &str) -> Result<AgentFacts, PortError> {
            Ok(AgentFacts::default())
        }
    }

    impl SweepFacts for Old {
        fn cache_at(&self, ws: &str) -> Result<Option<u64>, PortError> {
            Ok(Some(if ws == "plain" {
                NOW - MERGE_SWEEP_MS
            } else {
                NOW
            }))
        }
        fn merged(&self, _: &str) -> Result<bool, PortError> {
            Ok(false)
        }
        fn clean(&self, _: &str) -> Result<bool, PortError> {
            Ok(true)
        }
        fn rm_ok(&self, _: &str) -> Result<bool, PortError> {
            Ok(false)
        }
        fn open_proposals(&self, _: &str) -> Result<u64, PortError> {
            Ok(0)
        }
    }

    #[test]
    fn only_an_old_cache_is_refreshed() {
        let mut refreshed = Refreshed::default();
        sweep_merged(&state(&workspaces()), NOW, &|_| true, &Old, &mut refreshed);
        assert_eq!(refreshed.0, vec!["plain"]);
    }

    #[test]
    fn blocks_are_set_cleared_and_reported_only_on_change() {
        let mut snap = state(&json!({
            "a": { "created": "n", "repos": {} },
            "b": { "created": "n", "repos": {}, "removalBlocked": "merged-unsaved" },
            "c": { "created": "n", "repos": {}, "removalBlocked": "merged-unsaved" },
        }));
        let verdicts = BTreeMap::from([
            ("a".to_owned(), Verdict::MergedUnsaved),
            ("b".to_owned(), Verdict::Remove),
            ("c".to_owned(), Verdict::MergedUnsaved),
        ]);
        assert!(record_blocks(&mut snap, &verdicts));
        let marks: Vec<_> = snap
            .workspaces
            .values()
            .map(|workspace| workspace.removal_blocked.is_some())
            .collect();
        assert_eq!(marks, vec![true, false, true]);
        assert!(!record_blocks(&mut snap, &verdicts));
    }

    #[test]
    fn one_sidebar_takes_each_sweep_interval() {
        let mut snap = state(&json!({}));
        let start = 4_000_000_000_000;
        assert!(claim_sweep(&mut snap, start, MERGE_SWEEP_MS));
        assert!(!claim_sweep(&mut snap, start + 1, MERGE_SWEEP_MS));
        assert!(!claim_sweep(
            &mut snap,
            start + MERGE_SWEEP_MS - 1,
            MERGE_SWEEP_MS
        ));
        assert!(claim_sweep(
            &mut snap,
            start + MERGE_SWEEP_MS,
            MERGE_SWEEP_MS
        ));
    }

    #[test]
    fn a_stamp_from_a_clock_that_ran_ahead_expires() {
        let mut snap = state(&json!({}));
        snap.merge_sweep_at = Some(NOW + 9 * 3_600_000);
        assert!(claim_sweep(&mut snap, NOW, MERGE_SWEEP_MS));
        assert_eq!(snap.merge_sweep_at, Some(NOW));
        assert!(!claim_sweep(&mut snap, NOW + 1, MERGE_SWEEP_MS));
    }
}
