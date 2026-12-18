//! Live facts to a state.

use serde::Deserialize;

use crate::event::{
    CheckEvent, CiEvent, Event, GhEvent, Hook, MarkEvent, PhaseEvent, PhaseSet, WatchEvent,
};
use crate::model::{Blocker, PendingKind, State};
use crate::step::{Illegal, step};

/// The agent file as the hook wrote it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentFacts {
    /// `empty`, `idle`, `busy`, `done`, `bg`, `waiting` or `end`.
    pub state: String,
    /// The tool a `waiting` state is blocked on.
    pub tool: Option<String>,
    /// The running call.
    pub action: Option<String>,
    /// An `end` with work left unsaved.
    pub unsaved: bool,
}

/// What `overbridge phase` recorded.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PhaseFacts {
    /// `plan`, `implement` or `mob-review`.
    pub phase: String,
    /// The last review panel's findings, while the phase is `mob-review`.
    pub findings: Option<u32>,
}

/// One of the workspace's checks in the check queue.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CheckFacts {
    /// `queued`, `running` or `failed`.
    pub status: String,
    /// Checks in front, while queued.
    pub ahead: u32,
    /// The command group.
    pub group: Option<String>,
}

/// The claimed PR, read once from the GitHub facts (the one derivation of what a PR is waiting for).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PrFacts {
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    /// A draft.
    pub draft: bool,
    /// `success`, `failure` or `pending`.
    pub ci: Option<String>,
    /// Failing check names.
    pub failing: Vec<String>,
    /// Checks finished while pending.
    pub done: u32,
    /// Checks in all while pending.
    pub total: u32,
    /// `APPROVED`, `CHANGES_REQUESTED` or `REVIEW_REQUIRED`.
    pub decision: Option<String>,
    /// A requested reviewer.
    pub reviewer: Option<String>,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: Option<String>,
    /// `CLEAN`, `DIRTY`, `BEHIND`, `HAS_HOOKS`, `BLOCKED` or `UNSTABLE`.
    pub merge_state: Option<String>,
    /// In the merge queue.
    pub queued: bool,
}

/// The watch entry of the claimed PR.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WatchFacts {
    /// `watching`, `paused` or `stuck`.
    pub mark: String,
    /// What a stuck watch gave up on.
    pub what: Option<String>,
}

/// What waits on the user, counted.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Marks {
    /// Comment or propose changes awaiting approval.
    pub comments: u32,
    /// Requests awaiting approval.
    pub requests: u32,
    /// A local review ready to read.
    pub reviews: u32,
}

/// Everything a view knows of one workspace.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Facts {
    /// The agent file.
    pub agent: Option<AgentFacts>,
    /// The recorded phase.
    pub phase: Option<PhaseFacts>,
    /// The workspace's checks in the queue.
    pub checks: Vec<CheckFacts>,
    /// The claimed PR.
    pub pr: Option<PrFacts>,
    /// The watch entry.
    pub watch: Option<WatchFacts>,
    /// What waits on the user.
    pub marks: Marks,
    /// Open layers of the stack.
    pub layers_open: u32,
}

/// A derived state and the events the machine refused on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    /// The state.
    pub state: State,
    /// What was refused; the caller logs it.
    pub illegal: Vec<Illegal>,
}

fn blocker_of(tool: Option<&str>) -> Blocker {
    match tool {
        Some("AskUserQuestion") => Blocker::Question,
        Some("ExitPlanMode") => Blocker::Plan,
        Some(_) | None => Blocker::Permission,
    }
}

fn agent_events(agent: &AgentFacts) -> Vec<Event> {
    let session = Event::Hook(Hook::SessionStart);

    match agent.state.as_str() {
        "idle" | "done" => vec![session],
        "busy" => vec![
            session,
            Event::Hook(Hook::Working {
                action: agent.action.clone(),
            }),
        ],
        "bg" => vec![session, Event::Hook(Hook::Background)],
        "waiting" => vec![
            session,
            Event::Hook(Hook::Blocked {
                on: blocker_of(agent.tool.as_deref()),
            }),
        ],
        "end" => vec![
            session,
            Event::Hook(Hook::SessionEnd {
                unsaved: agent.unsaved,
            }),
        ],
        _ => Vec::new(),
    }
}

fn phase_events(phase: &PhaseFacts) -> Vec<Event> {
    let set = match phase.phase.as_str() {
        "plan" => PhaseSet::Planning,
        "implement" => PhaseSet::Implementing,
        "mob-review" => PhaseSet::MobReview,
        _ => return Vec::new(),
    };
    let mut events = vec![Event::Phase(PhaseEvent::Set(set))];

    if set == PhaseSet::MobReview
        && let Some(count) = phase.findings.filter(|count| *count > 0)
    {
        events.push(Event::Phase(PhaseEvent::ReviewFindings { count }));
    }

    events
}

/// The check that matters: a running one, else the nearest queued, else a failed one.
fn check_events(checks: &[CheckFacts]) -> Vec<Event> {
    let running = checks.iter().find(|check| check.status == "running");
    let queued = checks
        .iter()
        .filter(|check| check.status == "queued")
        .min_by_key(|check| check.ahead);
    let failed = checks.iter().find(|check| check.status == "failed");

    if let Some(check) = running {
        return vec![
            Event::Check(CheckEvent::Queued { ahead: 0 }),
            Event::Check(CheckEvent::Started {
                group: check.group.clone(),
            }),
        ];
    }
    if let Some(check) = queued {
        return vec![Event::Check(CheckEvent::Queued { ahead: check.ahead })];
    }

    failed.map_or_else(Vec::new, |check| {
        vec![
            Event::Check(CheckEvent::Queued { ahead: 0 }),
            Event::Check(CheckEvent::Started {
                group: check.group.clone(),
            }),
            Event::Check(CheckEvent::Failed {
                group: check.group.clone(),
            }),
        ]
    })
}

fn ci_event(pr: &PrFacts) -> Option<Event> {
    let ci = match pr.ci.as_deref()? {
        "success" => CiEvent::Green,
        "failure" => CiEvent::Failed {
            failing: pr.failing.clone(),
        },
        "pending" => CiEvent::Running {
            done: pr.done,
            total: pr.total,
        },
        _ => return None,
    };

    Some(Event::Gh(GhEvent::Ci(ci)))
}

fn review_event(pr: &PrFacts) -> Option<Event> {
    match pr.decision.as_deref()? {
        "APPROVED" => Some(Event::Gh(GhEvent::Approved)),
        "CHANGES_REQUESTED" => Some(Event::Gh(GhEvent::ChangesRequested)),
        "REVIEW_REQUIRED" => Some(Event::Gh(GhEvent::ReviewRequested {
            who: pr.reviewer.clone(),
        })),
        _ => None,
    }
}

fn verdict_event(pr: &PrFacts) -> Option<Event> {
    if pr.mergeable.as_deref() == Some("CONFLICTING") || pr.merge_state.as_deref() == Some("DIRTY")
    {
        return Some(Event::Gh(GhEvent::Conflicted));
    }

    match pr.merge_state.as_deref()? {
        "BEHIND" => Some(Event::Gh(GhEvent::Behind)),
        "CLEAN" | "HAS_HOOKS" if !pr.draft => Some(Event::Gh(GhEvent::Mergeable)),
        _ => None,
    }
}

fn pr_events(pr: &PrFacts) -> Vec<Event> {
    let mut events = vec![Event::Gh(GhEvent::PrOpened { draft: pr.draft })];

    match pr.state.as_str() {
        "MERGED" => events.push(Event::Gh(GhEvent::Merged)),
        "CLOSED" => events.push(Event::Gh(GhEvent::Closed)),
        _ => {
            events.extend(ci_event(pr));
            events.extend(review_event(pr));
            events.extend(verdict_event(pr));
            if pr.queued {
                events.push(Event::Gh(GhEvent::MergeQueued));
            }
        }
    }

    events
}

fn watch_events(watch: &WatchFacts) -> Vec<Event> {
    let enrolled = Event::Watch(WatchEvent::Enrolled);

    match watch.mark.as_str() {
        "watching" => vec![enrolled],
        "paused" => vec![enrolled, Event::Watch(WatchEvent::Paused)],
        "stuck" => {
            let what = watch.what.clone().unwrap_or_else(|| "stuck".to_owned());

            vec![enrolled, Event::Watch(WatchEvent::Exhausted { what })]
        }
        _ => Vec::new(),
    }
}

fn mark_events(marks: Marks) -> Vec<Event> {
    [
        (PendingKind::CommentApproval, marks.comments),
        (PendingKind::Request, marks.requests),
        (PendingKind::ReviewToRead, marks.reviews),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(kind, count)| {
        Event::Mark(MarkEvent::Set {
            kind,
            count,
            detail: None,
        })
    })
    .collect()
}

/// The events that bring an empty state to what `facts` say, agent first.
fn events_of(facts: &Facts) -> Vec<Event> {
    let mut events = Vec::new();

    events.extend(facts.agent.iter().flat_map(agent_events));
    events.extend(facts.phase.iter().flat_map(phase_events));
    events.extend(check_events(&facts.checks));
    events.extend(facts.pr.iter().flat_map(pr_events));
    events.extend(facts.watch.iter().flat_map(watch_events));
    events.extend(mark_events(facts.marks));

    if facts.layers_open > 0 {
        events.push(Event::Gh(GhEvent::Layers {
            open: facts.layers_open,
        }));
    }

    events
}

/// The state `facts` describe at `at` (epoch ms). Deterministic: the same facts give the same state.
#[must_use]
pub fn derive(facts: &Facts, at: u64) -> Derived {
    let mut state = State::default();
    let mut illegal = Vec::new();

    for event in events_of(facts) {
        match step(&state, &event, at) {
            Ok(next) => state = next,
            Err(refused) => illegal.push(refused),
        }
    }

    Derived { state, illegal }
}
