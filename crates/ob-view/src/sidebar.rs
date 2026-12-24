//! `sidebarModel` and `agentModel` of `src/gui-model.ts`.

use std::collections::BTreeMap;
use std::time::Duration;

use ob_proto::agent::{self, AgentState, TurnSummary};
use ob_proto::extra::Extra;
use ob_proto::gui::{
    Agent, AgentSettings, BrowserCard, ContextUse, LimitWindow, Priority, RecentTool, RepoClaim,
    RowDecor, Sidebar, SidebarDecorator, SidebarRow, StateCard, UsageLimits,
};
use ob_state::{
    Gauge, GroupFacts, Headline, Limit, Limits, busy_headline, card_id, rank_of, sidebar_label,
};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::Ordered;

/// What the sidebar reads of a repo's claim.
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
}

/// What the sidebar reads of an iceboxed workspace.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IceboxIn {
    /// Present when the workspace waits on something.
    #[serde(default)]
    pub blocked: Option<Value>,
}

/// What the sidebar reads of a workspace.
#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceIn {
    #[serde(default)]
    pub repos: Ordered<ClaimIn>,
    #[serde(default)]
    pub iceboxed: Option<IceboxIn>,
    #[serde(default)]
    pub tasks: Value,
}

/// What the state card reads of a watched PR.
#[derive(Debug, Clone, Deserialize)]
pub struct WatchIn {
    #[serde(default)]
    pub ws: String,
    #[serde(default)]
    pub paused: Option<String>,
}

/// What the state card reads of a nudge record.
#[derive(Debug, Clone, Deserialize)]
pub struct NudgeIn {
    #[serde(default)]
    pub flagged: Option<String>,
    #[serde(default)]
    pub prs: Vec<String>,
}

/// What the sidebar reads of `state.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct StateIn {
    pub workspaces: Ordered<WorkspaceIn>,
    /// Watched PRs by `owner/name#number`.
    #[serde(default)]
    pub watching: BTreeMap<String, WatchIn>,
    #[serde(default)]
    pub nudges: BTreeMap<String, NudgeIn>,
}

/// What the GUI keeps of an agent file (`agentFile` in `src/gui-model.ts`). Read without
/// `agent::File`'s catch-all for unknown fields: serde buffers a whole object to fill one, and this is read per workspace.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIn {
    pub state: AgentState,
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

/// What the sidebar reads of a workspace's top cache.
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
}

/// A link row of a top cache; only an item row names an item.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkIn {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub item: Option<LinkItemIn>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkItemIn {
    pub id: String,
}

/// What a decorator said of one workspace.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecorRowIn {
    #[serde(default)]
    pub sort: Option<serde_json::Number>,
    #[serde(default)]
    pub group: Option<String>,
}

/// What the sidebar reads of a decorator's record.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecorRecordIn {
    #[serde(default, deserialize_with = "readable_rows")]
    pub rows: BTreeMap<String, DecorRowIn>,
}

/// The rows that read; a bad one is dropped rather than losing the record.
fn readable_rows<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<BTreeMap<String, DecorRowIn>, D::Error> {
    Ok(BTreeMap::<String, Value>::deserialize(from)?
        .into_iter()
        .filter_map(|(ws, row)| Some((ws, serde_json::from_value(row).ok()?)))
        .collect())
}

/// The inputs of `GET /view/sidebar`: the state and, per workspace, its agent file, last turn receipt, top cache and
/// context reading.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub state: StateIn,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentIn>,
    #[serde(default)]
    pub turns: BTreeMap<String, TurnSummary>,
    /// Each workspace's state card, built by the caller from the files (see `facts`).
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
    /// The last few tool calls, newest first, by workspace.
    #[serde(default)]
    pub tools: BTreeMap<String, Vec<RecentTool>>,
    /// The readings still fresh, by workspace.
    #[serde(default)]
    pub contexts: BTreeMap<String, Gauge>,
    /// `limits.json` as parsed, stale or not.
    #[serde(default)]
    pub limits: Option<Value>,
    /// Epoch ms the limits are judged at.
    #[serde(default)]
    pub now: u64,
    #[serde(default)]
    pub version: Option<String>,
    /// The decorators of the workspaces list, in config order.
    #[serde(default)]
    pub decorators: Vec<SidebarDecorator>,
    /// Each decorator's last record, by id.
    #[serde(default)]
    pub records: BTreeMap<String, DecorRecordIn>,
}

/// The inputs of `GET /view/agent/<ws>`.
#[derive(Debug, Clone, Deserialize)]
pub struct AgentInput {
    pub ws: String,
    #[serde(default)]
    pub agent: Option<AgentIn>,
    #[serde(default)]
    pub turn: Option<TurnSummary>,
    #[serde(default)]
    pub state: Option<StateCard>,
    #[serde(default)]
    pub browser: Option<BrowserCard>,
    /// Filled by the daemon, which reads the config this crate does not.
    #[serde(default)]
    pub settings: Option<AgentSettings>,
}

/// The agent file as the GUI sees it; none reads as `empty`.
fn agent_file(agent: Option<&AgentIn>) -> agent::File {
    let (state, rest) = agent.map_or((AgentState::Empty, None), |arg| {
        (arg.state.clone(), Some(arg))
    });

    agent::File {
        state,
        at: None,
        since: rest.and_then(|arg| arg.since),
        reason: rest.and_then(|arg| arg.reason.clone()),
        tool: rest.and_then(|arg| arg.tool.clone()),
        goal: rest.and_then(|arg| arg.goal.clone()),
        action: rest.and_then(|arg| arg.action.clone()),
        action_since: rest.and_then(|arg| arg.action_since),
        bg: None,
        extra: Extra::new(),
    }
}

/// The group key and wait start of a workspace, from its card and agent file (`ob_state::rank_of`).
fn grouping(
    card: Option<&StateCard>,
    agent: &agent::File,
    iceboxed: bool,
) -> (String, Option<u64>) {
    let mut pending: Vec<(&str, u64)> = card.map_or_default(|card| {
        card.pending
            .iter()
            .map(|item| (item.kind.as_str(), item.since))
            .collect()
    });
    // A server with no card for the workspace: read the agent file alone.
    let headline = match (card, &agent.state) {
        (Some(card), _) => card.headline.key.as_str(),
        (None, AgentState::Busy) => busy_headline(agent.action.as_deref()),
        (None, AgentState::Waiting) => {
            pending.push(("question", agent.since.unwrap_or(u64::MAX)));
            ""
        }
        (None, _) => "",
    };
    let rank = rank_of(&GroupFacts {
        headline,
        pending: &pending,
        since: agent.since,
        iceboxed,
        ..GroupFacts::default()
    });

    (
        rank.group.key().to_owned(),
        (rank.since != u64::MAX).then_some(rank.since),
    )
}

/// The title and item id a top cache names; the workspace name is no title.
pub(crate) fn named(ws: &str, head: &Headline) -> (Option<String>, Option<String>) {
    let label = sidebar_label(ws, head);

    ((label != ws).then_some(label), card_id(head))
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

/// The windows of `raw` that hold at `now`; none when neither does.
fn usage(raw: Option<&Value>, now: u64) -> Option<UsageLimits> {
    let now = Duration::from_millis(now).as_secs_f64() * 1000.0;
    let current = Limits::from_value(raw?)?.current(now);
    let window = |limit: Limit| LimitWindow {
        pct: limit.percent(),
        resets_at: limit.resets_at_ms(),
    };
    let limits = UsageLimits {
        five_hour: current.five_hour.map(window),
        weekly: current.weekly.map(window),
    };

    (limits.five_hour.is_some() || limits.weekly.is_some()).then_some(limits)
}

/// A claim with what the PR list says of its checks.
fn claimed(repo: &str, claim: &ClaimIn, checks: &[CheckIn]) -> RepoClaim {
    let found = claim.pr.and_then(|pr| {
        checks
            .iter()
            .find(|check| check.repo == repo && check.number == pr)
    });

    RepoClaim {
        repo: repo.to_owned(),
        branch: claim.branch.clone(),
        pr: claim.pr,
        ci: found.and_then(|check| check.ci.clone()),
        failing: found
            .and_then(|check| check.failing.clone())
            .unwrap_or_default(),
    }
}

fn decor_of(input: &Input, ws: &str) -> Option<RowDecor> {
    let mut decor = RowDecor::default();

    for SidebarDecorator { id, .. } in &input.decorators {
        let Some(row) = input.records.get(id).and_then(|record| record.rows.get(ws)) else {
            continue;
        };

        if let Some(sort) = &row.sort {
            decor.sort.insert(id.clone(), sort.clone());
        }
        if let Some(group) = &row.group {
            decor.group.insert(id.clone(), group.clone());
        }
    }

    (decor != RowDecor::default()).then_some(decor)
}

/// One card per workspace, in the order `state.json` lists them.
#[must_use]
pub fn sidebar(input: &Input) -> Sidebar {
    Sidebar {
        restore: None,
        limits: usage(input.limits.as_ref(), input.now),
        server_version: input.version.clone(),
        decorators: input.decorators.clone(),
        workspaces: input
            .state
            .workspaces
            .iter()
            .map(|(ws, work)| {
                let agent = agent_file(input.agents.get(ws));
                let card = input.cards.get(ws);
                let (group, waiting_since) = grouping(card, &agent, work.iceboxed.is_some());

                let top = input.tops.get(ws);
                let (title, item) = top.map_or((None, None), |top| named(ws, &top.head));

                SidebarRow {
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
                    turn: input.turns.get(ws).cloned(),
                    inbox_unread: input.inbox.get(ws).copied(),
                    recent_tools: input.tools.get(ws).cloned().unwrap_or_default(),
                    repos: work
                        .repos
                        .iter()
                        .map(|(repo, claim)| claimed(repo, claim, &input.checks))
                        .collect(),
                    iceboxed: work.iceboxed.is_some(),
                    blocked: work
                        .iceboxed
                        .as_ref()
                        .is_some_and(|index| index.blocked.is_some()),
                    state: card.cloned(),
                    group: Some(group),
                    waiting_since,
                    tasks: ob_task::counts_of(work.tasks.as_array().map_or(&[], Vec::as_slice)),
                    decor: decor_of(input, ws),
                }
            })
            .collect(),
    }
}

/// A workspace's agent file and last turn; a workspace with no agent file reads as `empty`.
#[must_use]
pub fn agent(input: AgentInput) -> Agent {
    Agent {
        agent: agent_file(input.agent.as_ref()),
        ws: input.ws,
        turn: input.turn,
        state: input.state,
        browser: input.browser,
        settings: input.settings,
    }
}
