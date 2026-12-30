//! One sidebar row to one ship.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::gui::check_queue::CheckQueue;
use ob_proto::gui::perf::{ProcKind, Procs};
use ob_proto::gui::{AgentState, CheckKind, SidebarRow, StateProgress, UsageLimits};
use ob_state::Stage;
use serde::Deserialize as _;
use serde::de::value::{Error, StrDeserializer};

use super::{Place, Ship, Status, Views, race_of};
use crate::body::Body;
use crate::craft::Race;

/// The longest workspace name a label shows.
const LABEL_CHARS: usize = 12;

/// The ships of every workspace but the orchestrator and admin ones.
pub(super) fn ships(
    views: &Views<'_>,
    crews: &BTreeMap<&str, Race>,
    pins: &BTreeMap<String, Race>,
) -> Vec<Ship> {
    let spent = views.sidebar.limits.is_some_and(out_of_usage);
    let loads = views.procs.map_or_default(loads_of);
    views
        .sidebar
        .workspaces
        .iter()
        .filter(|row| !row.admin && !row.ws.starts_with('@'))
        .map(|row| {
            let progress = row.state.as_ref().and_then(|card| card.progress.as_ref());
            let current = progress.map_or(Stage::Implement, stage_of);
            let stage = if current == Stage::SyncMain {
                reached(row)
            } else {
                current
            };
            let check = check_body(row, views.queue);
            let mut repos = BTreeSet::new();
            let mut races = row
                .repos
                .iter()
                .filter(|claim| repos.insert(claim.repo.as_str()))
                .map(|claim| race_of(&claim.repo, pins));
            let own = races.next().unwrap_or_else(|| race_of(&row.ws, pins));
            // an armada's craft fly its race, whatever their repo
            let race = crews.get(row.ws.as_str()).copied().unwrap_or(own);
            Ship {
                ws: row.ws.clone(),
                label: label_of(row),
                race,
                pods: races.collect(),
                chevrons: row
                    .repos
                    .iter()
                    .map(|claim| claim.stack.len().saturating_sub(1))
                    .max()
                    .unwrap_or(0),
                stage,
                place: place_of(row, current, check),
                status: status_of(row, check, spent),
                load: loads.get(row.ws.as_str()).copied(),
                problems: row
                    .state
                    .as_ref()
                    .and_then(|card| card.problems)
                    .unwrap_or(0),
            }
        })
        .collect()
}

fn stage_named(name: &str) -> Option<Stage> {
    Stage::deserialize(StrDeserializer::<Error>::new(name)).ok()
}

/// A group the sidebar lists under "needs you" for a mark the card does not carry. A mergeable PR celebrates instead.
fn listed_as_needing_you(row: &SidebarRow) -> bool {
    match row.group.as_deref() {
        Some(
            "comment-proposals" | "waiting-for-input" | "plan-to-approve" | "requests" | "stuck",
        ) => true,
        Some("review-ready") => keys(row).all(|key| key != "ready.mergeable"),
        _ => false,
    }
}

/// A stage this build does not know reads as implement.
fn stage_of(progress: &StateProgress) -> Stage {
    if progress.mergeable {
        Stage::Mergeable
    } else {
        stage_named(&progress.current).unwrap_or(Stage::Implement)
    }
}

const fn body_of(stage: Stage) -> Body {
    match stage {
        Stage::Plan => Body::Plan,
        // a check stage with nothing queued or running is the agent at work
        Stage::Implement | Stage::Check | Stage::CheckFix | Stage::SyncMain => Body::Implement,
        Stage::Review | Stage::ReviewFix => Body::Review,
        Stage::Pr => Body::PullRequest,
        Stage::Ci | Stage::CiFix => Body::Ci,
        Stage::AiReview | Stage::AiFix => Body::AiReview,
        Stage::HumanReview | Stage::HumanFix => Body::HumanReview,
        Stage::Mergeable | Stage::Merged => Body::Merge,
    }
}

/// The furthest stage the work reached, syncing main aside.
fn reached(row: &SidebarRow) -> Stage {
    let cells = row
        .state
        .as_ref()
        .and_then(|card| card.progress.as_ref())
        .map_or_default(|progress| progress.cells.as_slice());
    Stage::ALL
        .into_iter()
        .zip(cells)
        .rfind(|(stage, cell)| {
            !matches!(stage, Stage::SyncMain | Stage::Merged)
                && matches!(cell.as_str(), "done" | "clean" | "running" | "failed")
        })
        .map_or(Stage::Implement, |(stage, _)| stage)
}

/// The body of the workspace's check. An older server names no kind, so the queue says only whether one runs.
fn check_body(row: &SidebarRow, queue: Option<&CheckQueue>) -> Option<Body> {
    if let Some(check) = row.state.as_ref().and_then(|card| card.check) {
        return Some(match check.kind {
            _ if !check.running => Body::CheckQueue,
            CheckKind::Lint | CheckKind::Deps => Body::Lint,
            CheckKind::Types => Body::Typecheck,
            CheckKind::Format => Body::Format,
            CheckKind::Test | CheckKind::Visual => Body::Test,
            CheckKind::Build => Body::Build,
            CheckKind::Budget
            | CheckKind::Docs
            | CheckKind::Codegen
            | CheckKind::Git
            | CheckKind::Other
            | CheckKind::Unknown => Body::Other,
        });
    }
    let mut mine = queue?
        .checks
        .iter()
        .filter(|check| check.ws == row.ws)
        .peekable();
    mine.peek()?;
    Some(if mine.any(|check| check.running) {
        Body::Other
    } else {
        Body::CheckQueue
    })
}

fn is_closed(row: &SidebarRow) -> bool {
    row.state
        .as_ref()
        .and_then(|card| card.progress.as_ref())
        .is_some_and(|progress| progress.closed)
}

fn keys(row: &SidebarRow) -> impl Iterator<Item = &str> {
    row.state.iter().flat_map(|card| {
        std::iter::once(&card.headline)
            .chain(&card.chips)
            .map(|line| line.key.as_str())
    })
}

fn has_conflict(row: &SidebarRow) -> bool {
    keys(row).any(|key| key.ends_with(".conflict"))
}

fn place_of(row: &SidebarRow, stage: Stage, check: Option<Body>) -> Place {
    if stage == Stage::Merged {
        Place::At(Body::Merge)
    } else if is_closed(row) {
        Place::CastOff
    } else if row.iceboxed {
        Place::At(Body::Icebox)
    } else if has_conflict(row) {
        Place::Hold(check.unwrap_or_else(|| body_of(reached(row))))
    } else if let Some(body) = check {
        Place::At(body)
    } else if stage == Stage::SyncMain {
        Place::Hold(body_of(reached(row)))
    } else {
        Place::At(body_of(stage))
    }
}

fn status_of(row: &SidebarRow, check: Option<Body>, spent: bool) -> Status {
    let card = row.state.as_ref();
    let agent = row.agent.state;
    let merged = card
        .and_then(|card| card.progress.as_ref())
        .is_some_and(|progress| stage_of(progress) == Stage::Merged);
    let needs_you = card.map_or(
        matches!(agent, AgentState::Waiting | AgentState::Login),
        |card| !card.pending.is_empty(),
    ) || listed_as_needing_you(row);
    let queued = check == Some(Body::CheckQueue);
    let working = agent == AgentState::Busy || (check.is_some() && !queued);
    let waiting = queued
        || row.hold.is_some()
        || matches!(agent, AgentState::Waiting | AgentState::Bg)
        || card.is_some_and(|card| {
            card.headline.class == "waiting" || (card.headline.key == "run.ci" && !working)
        });
    [
        (merged, Status::Merged),
        (is_closed(row), Status::Closed),
        // a blocked workspace is also iceboxed, and shows why it is frozen
        (row.iceboxed && !row.blocked, Status::Iceboxed),
        (needs_you, Status::NeedsYou),
        (row.blocked, Status::Blocked),
        (has_conflict(row), Status::Conflict),
        (
            keys(row).any(|key| key.starts_with("fixing.")),
            Status::Fixing,
        ),
        (
            keys(row).any(|key| key.starts_with("failure.")),
            Status::Failing,
        ),
        (
            spent && matches!(agent, AgentState::Busy | AgentState::Bg),
            Status::OutOfUsage,
        ),
        (waiting, Status::Waiting),
        (working, Status::Working),
    ]
    .into_iter()
    .find_map(|(applies, status)| applies.then_some(status))
    .unwrap_or(Status::Idle)
}

fn out_of_usage(limits: UsageLimits) -> bool {
    [limits.five_hour, limits.weekly]
        .into_iter()
        .flatten()
        .any(|window| window.pct >= 100)
}

fn loads_of(procs: &Procs) -> BTreeMap<&str, f64> {
    procs
        .groups
        .iter()
        .filter(|group| group.kind == ProcKind::Workspace)
        .map(|group| (group.name.as_str(), group.cpu_pct.get().clamp(0.0, 100.0)))
        .collect()
}

/// Never a title or prompt text. A long name loses leading `-` parts first, which keeps the number that tells ships apart.
fn label_of(row: &SidebarRow) -> String {
    row.item.clone().unwrap_or_else(|| {
        let mut name = row.ws.as_str();
        while name.chars().count() > LABEL_CHARS {
            let Some((_, rest)) = name.split_once('-') else {
                break;
            };
            name = rest;
        }
        name.chars().take(LABEL_CHARS).collect()
    })
}
