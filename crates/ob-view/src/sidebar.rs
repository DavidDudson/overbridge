use std::collections::BTreeMap;
use std::time::Duration;

use ob_history::runout::{LimitSpan, Risk, outlook};
use ob_proto::agent::TurnSummary;
use ob_proto::gui::{
    Agent, AgentSettings, AgentState, BrowserCard, ClaimJobs, ContextUse, FeedbackCounts, Figure,
    GroupLook, Hold, HoldStanding, LimitRisk, LimitWindow, MainCi, Priority, RepoClaim, RowAgent,
    RowDecor, Sidebar, SidebarDecorator, SidebarRow, StateCard, TopJob, UsageLimits,
};
use ob_state::{
    Finish, Flags, Gauge, GroupFacts, HeadLink, HeadPr, Headline, Held, Limit, Limits,
    busy_headline, card_id, rank_of, sidebar_label, standing,
};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::Ordered;
use crate::armadas;
use crate::hold::{Holds, hold_of};

pub(crate) const MAINS_FRESH_MS: u64 = 1_800_000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ClaimIn {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub pr: Option<u64>,
}

/// What the sidebar reads of a row of your PR list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CheckIn {
    pub repo: String,
    pub number: u64,
    #[serde(default)]
    pub ci: Option<String>,
    #[serde(default)]
    pub failing: Option<Vec<String>>,
    #[serde(default)]
    pub jobs: Option<JobsIn>,
    #[serde(default, rename = "checksCut")]
    pub checks_cut: bool,
    #[serde(default, rename = "botThreads")]
    pub bot_threads: Option<u64>,
}

/// A row's job counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct JobsIn {
    pub done: u64,
    pub total: u64,
    pub running: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IceboxIn {
    /// Set when waiting on something.
    #[serde(default)]
    pub blocked: Option<Value>,
    /// Untyped, so one odd record never fails the whole view.
    #[serde(default)]
    pub since: Option<Value>,
    #[serde(default)]
    pub reason: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceIn {
    #[serde(default)]
    pub repos: Ordered<ClaimIn>,
    #[serde(default)]
    pub iceboxed: Option<IceboxIn>,
    /// Untyped, like the record.
    #[serde(default)]
    pub waits: Value,
    #[serde(default)]
    pub stranded: Value,
    #[serde(default)]
    pub tasks: Value,
    #[serde(default)]
    pub review: Value,
    /// Untyped, like the record.
    #[serde(default)]
    pub admin: Value,
    #[serde(default, rename = "removalBlocked")]
    pub removal_blocked: Option<String>,
    #[serde(default, rename = "removeError")]
    pub remove_error: Option<String>,
    #[serde(default)]
    pub cleanup: Value,
    #[serde(default, rename = "markedForRemoval")]
    pub marked_for_removal: Value,
}

/// What the reader learns of a workspace that `state.json` and its card do not say. Only obd reads
/// git and the reaper, so the other fields stay false without it.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, each read from its own source"
)]
pub struct Marks {
    /// The reaper found unsaved work or could not read the workspace.
    pub unsaved: bool,
    /// A stopped agent left work behind.
    pub stalled: bool,
    pub cleanup_live: bool,
    pub local_review_live: bool,
    /// A check is queued or running.
    pub checks: bool,
    /// Set where `icebox.idle-days` may apply.
    pub icebox: Option<IceboxMark>,
}

/// `icebox.idle-days` and the newest commit of the claimed worktrees.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IceboxMark {
    pub after_days: u64,
    pub head_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WatchIn {
    #[serde(default)]
    pub ws: String,
    #[serde(default)]
    pub paused: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NudgeIn {
    #[serde(default)]
    pub flagged: Option<String>,
    #[serde(default)]
    pub prs: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StateIn {
    pub workspaces: Ordered<WorkspaceIn>,
    /// By `owner/name#number`.
    #[serde(default)]
    pub watching: BTreeMap<String, WatchIn>,
    #[serde(default)]
    pub nudges: BTreeMap<String, NudgeIn>,
}

/// No catch-all for unknown fields: serde buffers the whole object to fill one, and this is read per workspace.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIn {
    pub state: ob_proto::agent::AgentState,
    #[serde(default)]
    pub since: Option<u64>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub action_since: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopIn {
    #[serde(flatten)]
    pub head: Headline,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub priority_icon: Option<String>,
    /// The cache's link rows: the item and its parents, then the pull requests.
    #[serde(default)]
    pub links: Vec<LinkIn>,
    /// Every claimed branch has an open draft pull request.
    #[serde(default)]
    pub draft_only: bool,
    #[serde(default)]
    pub pr_active_at: Option<u64>,
}

/// A link row of a top cache; only an item row names an item.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkIn {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub item: Option<LinkItemIn>,
    #[serde(default)]
    pub pr: Option<LinkPrIn>,
}

/// The PR a top cache's link row names, with its checks.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkPrIn {
    pub repo: String,
    pub number: u64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub claimed: Option<bool>,
    #[serde(default)]
    pub stack: Vec<u64>,
    #[serde(default)]
    pub checks: Option<LinkChecksIn>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkChecksIn {
    #[serde(default)]
    pub jobs: Vec<TopJob>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkItemIn {
    pub id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecorRowIn {
    #[serde(default)]
    pub sort: Option<Figure>,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecorRecordIn {
    #[serde(default, deserialize_with = "readable_rows")]
    pub rows: BTreeMap<String, DecorRowIn>,
}

/// Bad rows are dropped, not the record.
fn readable_rows<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<BTreeMap<String, DecorRowIn>, D::Error> {
    Ok(BTreeMap::<String, Value>::deserialize(from)?
        .into_iter()
        .filter_map(|(ws, row)| Some((ws, serde_json::from_value(row).ok()?)))
        .collect())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub state: StateIn,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentIn>,
    #[serde(default)]
    pub turns: BTreeMap<String, TurnSummary>,
    /// By workspace; none where nothing was found.
    #[serde(default)]
    pub marks: BTreeMap<String, Marks>,
    /// Built by the caller from the files (see `facts`).
    #[serde(default)]
    pub cards: BTreeMap<String, StateCard>,
    #[serde(default)]
    pub tops: BTreeMap<String, TopIn>,
    /// The rows of your PR list, for the checks of claimed PRs.
    #[serde(default)]
    pub checks: Vec<CheckIn>,
    /// Unread inbox events, by workspace.
    #[serde(default)]
    pub inbox: BTreeMap<String, u64>,
    /// Unread events delivery gave up on, by workspace.
    #[serde(default)]
    pub stuck: BTreeMap<String, u64>,
    #[serde(default)]
    pub feedback: BTreeMap<String, FeedbackCounts>,
    /// Only fresh readings.
    #[serde(default)]
    pub contexts: BTreeMap<String, Gauge>,
    /// Stale or not.
    #[serde(default)]
    pub limits: Option<Value>,
    #[serde(default)]
    pub mains: Option<MainsIn>,
    /// Epoch ms the limits are judged at.
    #[serde(default)]
    pub now: u64,
    /// The root config's parsed `working-hours`, which the weekly limit is counted in.
    #[serde(default)]
    pub working_hours: Option<Value>,
    /// Minutes the local zone is east of UTC.
    #[serde(default)]
    pub offset_min: f64,
    #[serde(default)]
    pub version: Option<String>,
    /// In config order.
    #[serde(default)]
    pub decorators: Vec<SidebarDecorator>,
    #[serde(default)]
    pub groups: Vec<GroupLook>,
    /// By id.
    #[serde(default)]
    pub records: BTreeMap<String, DecorRecordIn>,
    #[serde(default)]
    pub holds: Holds,
    /// Each armada file, by name.
    #[serde(default)]
    pub armadas: Vec<armadas::Stored>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MainsIn {
    pub at: u64,
    #[serde(default)]
    pub repos: Vec<MainCi>,
    /// The repos no workspace claims, which the sidebar leaves out.
    #[serde(default)]
    pub others: Vec<MainCi>,
    /// The repos whose head answered with no check.
    #[serde(default)]
    pub bare: Vec<String>,
}

fn mains_of(raw: Option<&MainsIn>, now: u64) -> Vec<MainCi> {
    raw.filter(|read| now.saturating_sub(read.at) <= MAINS_FRESH_MS)
        .map_or_default(|read| {
            read.repos
                .iter()
                .cloned()
                .map(|main| MainCi {
                    at: Some(read.at),
                    ..main
                })
                .collect()
        })
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentInput {
    #[serde(default)]
    pub context: Option<ContextUse>,
    pub ws: String,
    #[serde(default)]
    pub agent: Option<AgentIn>,
    #[serde(default)]
    pub turn: Option<TurnSummary>,
    #[serde(default)]
    pub state: Option<StateCard>,
    #[serde(default)]
    pub browser: Option<BrowserCard>,
    /// Filled by the daemon; this crate reads no config.
    #[serde(default)]
    pub settings: Option<AgentSettings>,
}

/// None reads as `empty`.
fn row_agent(agent: Option<&AgentIn>) -> RowAgent {
    let (state, rest) = agent.map_or((AgentState::Empty, None), |arg| {
        (AgentState::from(&arg.state), Some(arg))
    });

    RowAgent {
        state,
        at: None,
        since: rest.and_then(|arg| arg.since),
        reason: rest.and_then(|arg| arg.reason.clone()),
        tool: rest.and_then(|arg| arg.tool.clone()),
        goal: rest.and_then(|arg| arg.goal.clone()),
        action: rest.and_then(|arg| arg.action.clone()),
        action_since: rest.and_then(|arg| arg.action_since),
        bg: None,
    }
}

/// What the workspace's record and marks add to its card, as the sidebar pane reads them.
fn flags(work: &WorkspaceIn, marks: Marks) -> (Flags, bool) {
    let said = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.is_empty());
    let review_to_read = marks.local_review_live;
    let finish = standing(
        marks.stalled.then_some(Finish::Stalled),
        marks.checks || review_to_read,
    );
    let stuck = said(&work.removal_blocked)
        || said(&work.remove_error)
        || marks.unsaved
        || finish.is_some();
    let cleanup_marked = if work.cleanup.is_null() {
        work.marked_for_removal
            .get("cause")
            .is_some_and(Value::is_string)
    } else {
        marks.cleanup_live
    };

    (
        Flags {
            stuck,
            checks: marks.checks,
            review_to_read,
        },
        cleanup_marked,
    )
}

/// Group key and wait start, ranked by `ob_state::rank_of`.
fn grouping(
    card: Option<&StateCard>,
    agent: &RowAgent,
    work: &WorkspaceIn,
    marks: Marks,
    hold: Option<&Hold>,
) -> (String, Option<u64>) {
    let mut pending: Vec<(&str, u64)> = card.map_or_default(|card| {
        card.pending
            .iter()
            .map(|item| (item.kind.as_str(), item.since))
            .collect()
    });
    // No card from the server: read the agent file alone.
    let headline = match (card, &agent.state) {
        (Some(card), _) => card.headline.key.as_str(),
        (None, AgentState::Busy) => busy_headline(agent.action.as_deref()),
        (None, AgentState::Login) => {
            pending.push(("login", agent.since.unwrap_or(u64::MAX)));
            ""
        }
        (None, AgentState::Waiting) => {
            pending.push(("question", agent.since.unwrap_or(u64::MAX)));
            ""
        }
        (None, _) => "",
    };
    let (flags, cleanup_marked) = flags(work, marks);

    pending.extend(flags.pending(agent.since.unwrap_or(u64::MAX)));

    // one that waits with its tab open is paused only at rest
    let at_rest = pending.is_empty()
        && !matches!(agent.state, AgentState::Busy)
        && (headline.is_empty() || headline.starts_with("rest.") || headline.starts_with("wait."));
    let waits = work.waits.as_array().is_some_and(|waits| !waits.is_empty());
    let standing = hold
        .and_then(|hold| hold.standing)
        .or_else(|| (waits && at_rest).then_some(HoldStanding::Paused));
    let tabless = work.iceboxed.is_some();
    let rank = rank_of(&GroupFacts {
        headline,
        pending: &pending,
        since: agent.since,
        held: match standing {
            // an open tab is iceboxed or paused only at rest
            Some(HoldStanding::Iceboxed) if tabless || at_rest => Held::Iceboxed,
            Some(HoldStanding::Paused) if tabless || at_rest => Held::Paused,
            Some(HoldStanding::LocalReview) => Held::LocalReview,
            _ => Held::No,
        },
        removing: false,
        cleanup_marked,
    });

    (
        rank.group.key().to_owned(),
        (rank.since != u64::MAX).then_some(rank.since),
    )
}

/// The workspace name is no title.
pub(crate) fn named(ws: &str, head: &Headline) -> (Option<String>, Option<String>) {
    let label = sidebar_label(ws, head);

    ((label != ws).then_some(label), card_id(head))
}

/// The head of a top cache, whose link rows are read apart from it.
fn head_of(top: &TopIn) -> Headline {
    let links = top.links.iter().map(|link| HeadLink {
        pr: link.pr.as_ref().map(|pr| HeadPr {
            title: pr.title.clone(),
            claimed: pr.claimed,
        }),
    });

    Headline {
        links: links.collect(),
        ..top.head.clone()
    }
}

/// The link of the item the card names, not of one of its parents.
fn item_url(top: &TopIn, item: &str) -> Option<String> {
    let id = item.trim_start_matches('#');

    top.links
        .iter()
        .find(|link| link.item.as_ref().is_some_and(|found| found.id == id))
        .and_then(|link| link.url.clone())
}

/// The check-queue class a top cache names; none unless it has both the name and the glyph.
pub(crate) fn priority(name: Option<&str>, icon: Option<&str>) -> Option<Priority> {
    Some(Priority {
        name: name?.to_owned(),
        icon: icon?.to_owned(),
    })
}

/// None when neither window holds at `input.now`.
fn usage(input: &Input) -> Option<UsageLimits> {
    let now = Duration::from_millis(input.now).as_secs_f64();
    let current = Limits::from_value(input.limits.as_ref()?)?.current(now * 1000.0);
    let window = |span: LimitSpan, limit: Limit| {
        let progress = span.progress(
            limit.resets_at,
            now,
            input.working_hours.as_ref(),
            input.offset_min,
        );
        let found = outlook(limit.pct, progress);

        LimitWindow {
            pct: limit.percent(),
            resets_at: limit.resets_at_ms(),
            risk: Some(match found.risk {
                Risk::Low => LimitRisk::Low,
                Risk::Medium => LimitRisk::Medium,
                Risk::High => LimitRisk::High,
            }),
            projected: found.projected,
        }
    };
    let limits = UsageLimits {
        five_hour: current
            .five_hour
            .map(|limit| window(LimitSpan::FiveHour, limit)),
        weekly: current.weekly.map(|limit| window(LimitSpan::Weekly, limit)),
    };

    (limits.five_hour.is_some() || limits.weekly.is_some()).then_some(limits)
}

/// The checks of PR `pr` in `repo`, as the workspace's top cache holds them.
fn job_list(top: Option<&TopIn>, repo: &str, pr: Option<u64>) -> Vec<TopJob> {
    linked_pr(top, repo, pr)
        .and_then(|found| found.checks.as_ref())
        .map_or_default(|checks| checks.jobs.clone())
}

fn linked_pr<'top>(
    top: Option<&'top TopIn>,
    repo: &str,
    pr: Option<u64>,
) -> Option<&'top LinkPrIn> {
    top.into_iter()
        .flat_map(|top| &top.links)
        .filter_map(|link| link.pr.as_ref())
        .find(|found| found.repo == repo && Some(found.number) == pr)
}

/// A claim with what the PR list says of its checks, and the top cache of each one.
fn claimed(repo: &str, claim: &ClaimIn, checks: &[CheckIn], top: Option<&TopIn>) -> RepoClaim {
    let found = claim.pr.and_then(|pr| {
        checks
            .iter()
            .find(|check| check.repo == repo && check.number == pr)
    });

    RepoClaim {
        job_list: job_list(top, repo, claim.pr),
        stack: linked_pr(top, repo, claim.pr).map_or_default(|found| found.stack.clone()),
        repo: repo.to_owned(),
        branch: claim.branch.clone(),
        pr: claim.pr,
        ci: found.and_then(|check| check.ci.clone()),
        failing: found
            .and_then(|check| check.failing.clone())
            .unwrap_or_default(),
        jobs: found.and_then(|check| {
            check.jobs.map(|jobs| ClaimJobs {
                done: jobs.done,
                total: jobs.total,
                running: jobs.running,
                cut: check.checks_cut,
            })
        }),
    }
}

fn decor_of(input: &Input, ws: &str) -> Option<RowDecor> {
    let mut decor = RowDecor::default();

    for SidebarDecorator { id, .. } in &input.decorators {
        let Some(row) = input.records.get(id).and_then(|record| record.rows.get(ws)) else {
            continue;
        };

        if let Some(sort) = &row.sort {
            decor.sort.insert(id.clone(), *sort);
        }
        if let Some(group) = &row.group {
            decor.group.insert(id.clone(), group.clone());
        }
    }

    (decor != RowDecor::default()).then_some(decor)
}

const DAY_MS: u64 = 86_400_000;

/// Whole days a draft-only workspace has been idle, once past `icebox.idle-days`; a hint, nothing acts on it.
fn idle_days(input: &Input, ws: &str, work: &WorkspaceIn, mark: IceboxMark) -> Option<u64> {
    let top = input.tops.get(ws).filter(|top| top.draft_only)?;
    let agent = input.agents.get(ws);
    let set_aside = work.iceboxed.is_some() || !work.review.is_null() || !work.admin.is_null();
    let working = agent.is_some_and(|agent| {
        matches!(
            agent.state,
            ob_proto::agent::AgentState::Busy | ob_proto::agent::AgentState::Bg
        )
    });
    let last = [
        top.pr_active_at,
        mark.head_at,
        agent.and_then(|agent| agent.since),
        input.turns.get(ws).and_then(|turn| turn.ended_at),
    ]
    .into_iter()
    .flatten()
    .max()?;
    let age = input.now.checked_sub(last)?;

    (!set_aside && !working && age > mark.after_days.saturating_mul(DAY_MS)).then_some(age / DAY_MS)
}

/// In `state.json` order.
#[must_use]
pub fn sidebar(input: &Input) -> Sidebar {
    let members = armadas::membership(&input.armadas);

    Sidebar {
        restore: None,
        limits: usage(input),
        mains: mains_of(input.mains.as_ref(), input.now),
        server_version: input.version.clone(),
        decorators: input.decorators.clone(),
        groups: input.groups.clone(),
        workspaces: input
            .state
            .workspaces
            .iter()
            .map(|(ws, work)| {
                let agent = row_agent(input.agents.get(ws));
                let card = input.cards.get(ws);
                // a review environment is listed apart, with no group, as in the sidebar pane
                let review = !work.review.is_null();
                let marks = input.marks.get(ws).copied().unwrap_or_default();
                let stranded = work.stranded.get("why").and_then(Value::as_str);
                let hold = hold_of(ws, work.iceboxed.as_ref(), stranded, &input.holds);
                let grouped = (!review).then(|| grouping(card, &agent, work, marks, hold.as_ref()));
                let (group, waiting_since) =
                    grouped.map_or((None, None), |(group, since)| (Some(group), since));

                let top = input.tops.get(ws);
                let (title, item) = top.map_or((None, None), |top| named(ws, &head_of(top)));

                SidebarRow {
                    armada: members.get(ws).cloned(),
                    title,
                    item_url: top
                        .zip(item.as_deref())
                        .and_then(|(top, item)| item_url(top, item)),
                    item,
                    priority: top.and_then(|top| {
                        priority(top.priority.as_deref(), top.priority_icon.as_deref())
                    }),
                    context: input.contexts.get(ws).map(|read| ContextUse {
                        pct: read.pct,
                        compacted: read.compacted,
                    }),
                    ws: ws.to_owned(),
                    agent,
                    turn: input.turns.get(ws).cloned().map(Into::into),
                    remove_error: work.remove_error.clone().filter(|why| !why.is_empty()),
                    inbox_unread: input.inbox.get(ws).copied(),
                    inbox_stuck: input.stuck.get(ws).copied(),
                    repos: work
                        .repos
                        .iter()
                        .map(|(repo, claim)| {
                            claimed(repo, claim, &input.checks, input.tops.get(ws))
                        })
                        .collect(),
                    iceboxed: work.iceboxed.is_some(),
                    blocked: work
                        .iceboxed
                        .as_ref()
                        .is_some_and(|index| index.blocked.is_some()),
                    state: card.cloned(),
                    group,
                    review,
                    admin: !work.admin.is_null(),
                    waiting_since,
                    tasks: ob_task::counts_of(work.tasks.as_array().map_or(&[], Vec::as_slice)),
                    tasks_done: ob_task::done_of(work.tasks.as_array().map_or(&[], Vec::as_slice)),
                    feedback: input.feedback.get(ws).copied(),
                    decor: decor_of(input, ws),
                    hold,
                    idle_days: marks
                        .icebox
                        .and_then(|mark| idle_days(input, ws, work, mark)),
                }
            })
            .collect(),
    }
}

/// No agent file reads as `empty`.
#[must_use]
pub fn agent(input: AgentInput) -> Agent {
    Agent {
        agent: row_agent(input.agent.as_ref()),
        ws: input.ws,
        turn: input.turn.map(Into::into),
        state: input.state,
        browser: input.browser,
        settings: input.settings,
        context: input.context,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_claim_carries_the_checks_its_top_cache_holds_for_the_same_pr() {
        let input: Input = serde_json::from_value(json!({
            "now": 0,
            "state": { "workspaces": { "w1": { "repos": {
                "app": { "branch": "feat/x", "pr": 7 },
                "web": { "branch": "feat/x", "pr": 8 }
            } } } },
            "tops": { "w1": { "links": [
                { "pr": { "repo": "app", "number": 7, "checks": { "jobs": [
                    { "name": "test", "state": "running" }
                ] } } },
                { "pr": { "repo": "web", "number": 9, "checks": { "jobs": [
                    { "name": "lint", "state": "passed" }
                ] } } }
            ] } }
        }))
        .unwrap();

        let got: Vec<(String, Vec<String>)> = sidebar(&input).workspaces[0]
            .repos
            .iter()
            .map(|claim| {
                let names = claim.job_list.iter().map(|job| job.name.clone()).collect();

                (claim.repo.clone(), names)
            })
            .collect();

        assert_eq!(
            got,
            [
                ("app".to_owned(), vec!["test".to_owned()]),
                ("web".to_owned(), Vec::new()),
            ]
        );
    }

    #[test]
    fn only_a_quiet_draft_only_workspace_carries_its_idle_days() {
        let day = DAY_MS;
        let now = 100 * day;
        let row = |top: Value, more: Value| {
            let mut input = json!({
                "now": now,
                "state": { "workspaces": { "w1": {} } },
                "tops": { "w1": top },
                "marks": { "w1": { "icebox": { "afterDays": 14 } } }
            });
            for (key, value) in more.as_object().unwrap() {
                input[key] = value.clone();
            }
            let input: Input = serde_json::from_value(input).unwrap();

            sidebar(&input).workspaces[0].idle_days
        };
        let draft =
            |days_ago: u64| json!({ "draftOnly": true, "prActiveAt": now - days_ago * day });
        let agent = |state: &str, days_ago: u64| json!({ "agents": { "w1": { "state": state, "since": now - days_ago * day } } });
        let head = |days_ago: u64| json!({ "marks": { "w1": { "icebox": { "afterDays": 14, "headAt": now - days_ago * day } } } });

        let cases = [
            ("past the limit", draft(21), json!({}), Some(21)),
            ("at the limit", draft(14), json!({}), None),
            (
                "a ready pull request",
                json!({ "prActiveAt": 0 }),
                json!({}),
                None,
            ),
            ("key unset", draft(21), json!({ "marks": {} }), None),
            ("a newer commit", draft(21), head(2), None),
            ("an older commit", draft(21), head(30), Some(21)),
            ("a newer agent state", draft(21), agent("idle", 3), None),
            (
                "a newer turn",
                draft(21),
                json!({ "turns": { "w1": { "endedAt": now - day } } }),
                None,
            ),
            ("a working agent", draft(21), agent("busy", 21), None),
            (
                "iceboxed",
                draft(21),
                json!({ "state": { "workspaces": { "w1": { "iceboxed": { "since": "x" } } } } }),
                None,
            ),
        ];

        for (name, top, more, want) in cases {
            assert_eq!(row(top, more), want, "{name}");
        }
    }

    #[test]
    fn a_workspaces_record_and_marks_move_it_as_in_the_sidebar_pane() {
        let input: Input = serde_json::from_value(json!({
            "now": 0,
            "state": { "workspaces": {
                "blocked": { "removalBlocked": "merged-unsaved" },
                "failed": { "removeError": "boom" },
                "unsaved": {},
                "stalled": {},
                "checking": {},
                "expected": {},
                "local": {},
                "marked": { "markedForRemoval": { "cause": "merged" } },
                "cleanup": { "cleanup": { "reason": "split" } },
                "outdated": { "cleanup": { "reason": "split" } },
                "review": { "review": { "slug": "o/r", "pr": 7 } }
            } },
            "marks": {
                "unsaved": { "unsaved": true },
                "stalled": { "stalled": true },
                "checking": { "checks": true },
                "expected": { "stalled": true, "checks": true },
                "local": { "stalled": true, "localReviewLive": true },
                "cleanup": { "cleanupLive": true },
                "review": { "unsaved": true }
            }
        }))
        .expect("input");

        let rows: Vec<(String, Option<String>, bool)> = sidebar(&input)
            .workspaces
            .into_iter()
            .map(|row| (row.ws, row.group, row.review))
            .collect();
        let row = |ws: &str, group: &str| (ws.to_owned(), Some(group.to_owned()), false);

        assert_eq!(
            rows,
            [
                row("blocked", "stuck"),
                row("failed", "stuck"),
                row("unsaved", "stuck"),
                row("stalled", "stuck"),
                row("checking", "waiting-on-checks"),
                row("expected", "waiting-on-checks"),
                row("local", "review-ready"),
                row("marked", "done"),
                row("cleanup", "done"),
                row("outdated", "idle"),
                ("review".to_owned(), None, true),
            ]
        );
    }

    #[test]
    fn an_expired_login_is_paused_unless_held_by_hand() {
        let input: Input = serde_json::from_value(json!({
            "now": 0,
            "state": { "workspaces": {
                "logged-out": {},
                "by-hand": { "iceboxed": { "since": "x" } }
            } },
            "agents": {
                "logged-out": { "state": "login" },
                "by-hand": { "state": "login" }
            }
        }))
        .expect("input");

        let groups: Vec<(String, Option<String>)> = sidebar(&input)
            .workspaces
            .into_iter()
            .map(|row| (row.ws, row.group))
            .collect();
        let row = |ws: &str, group: &str| (ws.to_owned(), Some(group.to_owned()));

        assert_eq!(
            groups,
            [row("logged-out", "paused"), row("by-hand", "iceboxed")]
        );
    }

    #[test]
    fn an_open_tab_put_to_sleep_is_paused_only_at_rest() {
        let input: Input = serde_json::from_value(json!({
            "now": 0,
            "state": { "workspaces": { "asking": {}, "resting": {}, "working": {} } },
            "agents": {
                "asking": { "state": "waiting" },
                "resting": { "state": "idle" },
                "working": { "state": "busy" }
            },
            "holds": { "asleep": { "asking": 1, "resting": 1, "working": 1 } }
        }))
        .expect("input");

        let paused: Vec<String> = sidebar(&input)
            .workspaces
            .into_iter()
            .filter(|row| row.group.as_deref() == Some("paused"))
            .map(|row| row.ws)
            .collect();

        assert_eq!(paused, ["resting"]);
    }
}
