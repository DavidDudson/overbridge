//! The agent state the hook records for a workspace, read into a card (`readAgentDetail`, `glyphFor` and `entryFor` of `src/agent-state.ts` and `src/sidebar.ts`).

use ob_proto::agent::AgentState;
use serde_json::{Map, Value};

use crate::entry::{Entry, Section};
use crate::look::TabBadge;

/// Shown when no state has been recorded, or it has gone stale.
const UNKNOWN_GLYPH: &str = "·";

/// The longest a tool name or goal may be before it is not drawn.
const TOOL_NAME_MAX: usize = 64;

/// The longest a goal may be.
const GOAL_MAX: usize = 32;

/// An `action` older than this is a call whose end the hook never saw.
const ACTION_MAX_MS: f64 = 30.0 * 60_000.0;

/// What the hook recorded of a workspace's agent, once checked for age and shape.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentDetail {
    pub state: AgentState,
    pub reason: Option<String>,
    pub since: Option<f64>,
    pub tool: Option<String>,
    pub goal: Option<String>,
    pub action: Option<String>,
    pub action_since: Option<f64>,
    /// Running subagents plus live background shells.
    pub agents: u64,
}

/// What the agent file's reader needs besides the file: the clock and what is running beside it.
#[derive(Debug, Clone, Copy)]
pub struct AgentWorld<Alive> {
    pub now: f64,
    /// Subagent markers younger than their limit.
    pub subagents: u64,
    /// Whether a recorded background pid is still running.
    pub alive: Alive,
}

/// How long a recorded state stays true: `busy` is refreshed by every tool call, `end` never goes stale.
fn stale_ms(state: &str) -> f64 {
    match state {
        "busy" => 600_000.0,
        "end" => f64::INFINITY,
        _ => 86_400_000.0,
    }
}

/// Whether `text` is a name the card may draw: 1 to 64 of letters, digits, `_`, `.`, `:` and `-`.
fn is_tool_name(text: &str) -> bool {
    (1..=TOOL_NAME_MAX).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

/// Whether `text` is a goal as the hook writes it: a letter, then letters and spaces, 32 at most.
fn is_goal(text: &str) -> bool {
    text.len() <= GOAL_MAX
        && text
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphabetic() || byte == b' ')
}

fn text_of(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn number_of(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key).and_then(Value::as_f64)
}

/// The optional fields of a record, each kept only when it is well formed and not stale.
fn detail_of(map: &Map<String, Value>, known: &str, agents: u64, now: f64) -> AgentDetail {
    let action_since = number_of(map, "actionSince");
    let action = text_of(map, "action").filter(|text| {
        is_tool_name(text) && action_since.is_none_or(|began| now - began < ACTION_MAX_MS)
    });

    AgentDetail {
        state: AgentState::Unrecognized(known.to_owned()),
        reason: None,
        since: number_of(map, "since").or_else(|| number_of(map, "at")),
        tool: text_of(map, "tool").filter(|text| known == "waiting" && is_tool_name(text)),
        goal: text_of(map, "goal").filter(|text| is_goal(text)),
        action_since: action.as_ref().and(action_since),
        action,
        agents,
    }
}

/// The record in `raw`, or none when it is not a record, names no known state, or is stale.
///
/// `done` reads as `busy` while subagents run (Claude is still working), else `bg` while recorded background shells run. A subagent keeps a quiet `busy` alive.
#[must_use]
pub fn parse_agent_detail<Alive: Fn(f64) -> bool>(
    raw: &Value,
    world: &AgentWorld<Alive>,
) -> Option<AgentDetail> {
    let map = raw.as_object()?;
    let known = ["empty", "idle", "busy", "done", "bg", "waiting", "end"]
        .into_iter()
        .find(|name| map.get("state").and_then(Value::as_str) == Some(name))?;
    let running = world.subagents > 0;

    if number_of(map, "at")
        .is_some_and(|at| world.now - at > stale_ms(known) && !(known == "busy" && running))
    {
        return None;
    }

    let live = map.get("bg").and_then(Value::as_array).map_or(0, |pids| {
        pids.iter()
            .filter(|pid| pid.as_f64().is_some_and(&world.alive))
            .count()
    });
    let live = u64::try_from(live).unwrap_or(0);
    let mut detail = detail_of(map, known, world.subagents.saturating_add(live), world.now);

    if known == "done" && running {
        detail.state = AgentState::Busy;
    } else if known == "done" && live > 0 {
        detail.state = AgentState::Bg;
    } else {
        detail.state = serde_json::from_value(Value::String(known.to_owned())).ok()?;
        detail.reason = text_of(map, "reason");
    }

    Some(detail)
}

/// The glyph of an agent state, or a dot when none is known.
#[must_use]
pub const fn glyph_for(state: Option<&AgentState>) -> &'static str {
    match state {
        Some(AgentState::Empty) => "\u{f0394}",
        Some(AgentState::Idle) => "\u{f04b2}",
        Some(AgentState::Busy) => "\u{f04e6}",
        Some(AgentState::Done) => "\u{f012c}",
        Some(AgentState::Bg) => "\u{f051f}",
        Some(AgentState::Waiting) => "\u{f02d7}",
        Some(AgentState::End) => "\u{f0159}",
        Some(AgentState::Unrecognized(_)) | None => UNKNOWN_GLYPH,
    }
}

/// What a card reads beside its tab: the agent record, the open proposals and the tab's badge.
#[derive(Debug, Clone, Copy, Default)]
pub struct CardInputs<'a> {
    pub detail: Option<&'a AgentDetail>,
    pub proposals: u64,
    pub badge: Option<&'a TabBadge>,
}

/// The card for `tab`: its agent state and glyph, a pending proposal making it `waiting`, and the detail fields it copies.
#[must_use]
pub fn entry_for(tab: &str, section: Section, label: &str, inputs: &CardInputs<'_>) -> Entry {
    let waiting = inputs.proposals > 0;
    let state = if waiting {
        Some(AgentState::Waiting)
    } else {
        inputs.detail.map(|found| found.state.clone())
    };
    let titled = inputs.badge.map_or_else(
        || label.to_owned(),
        |badge| {
            if badge.count > 0 {
                format!("{label} {}", badge.count)
            } else {
                label.to_owned()
            }
        },
    );
    let mut entry = Entry {
        tab: tab.to_owned(),
        section,
        glyph: glyph_for(state.as_ref()).to_owned(),
        state,
        label: titled,
        badge: inputs.badge.cloned(),
        ..Entry::default()
    };

    entry.proposals = u32::try_from(inputs.proposals).unwrap_or(u32::MAX);

    if let Some(found) = inputs.detail {
        entry.tool = found.tool.clone().filter(|_| !waiting);
        entry.since = found.since;
        entry.agents = u32::try_from(found.agents).unwrap_or(u32::MAX);
        entry.goal = found.goal.clone().filter(|text| !text.is_empty());
        entry.action = found.action.clone().filter(|text| !text.is_empty());
        entry.action_since = found.action_since;
    }

    entry
}
