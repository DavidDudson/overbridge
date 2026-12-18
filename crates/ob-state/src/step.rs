//! The transition function.

use std::fmt;

use crate::event::{
    CheckEvent, CiEvent, Event, GhEvent, Hook, MarkEvent, PhaseEvent, PhaseSet, UserEvent,
    WatchEvent,
};
use crate::model::{
    Agent, Blocker, CheckRun, Ci, Merge, Pending, PendingKind, Phase, Review, ReviewRun, State,
    Watch,
};

/// The region an illegal event was aimed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// The agent.
    Agent,
    /// The local phase.
    Phase,
    /// CI.
    Ci,
    /// Review.
    Review,
    /// Merge.
    Merge,
    /// The watch.
    Watch,
    /// The pending set.
    Pending,
}

/// An event the state does not allow. The state is left as it was; the caller logs this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Illegal {
    /// The region that refused.
    pub region: Region,
    /// Why.
    pub reason: &'static str,
}

impl Region {
    /// The region's name as logs and the decision record write it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Phase => "phase",
            Self::Ci => "ci",
            Self::Review => "review",
            Self::Merge => "merge",
            Self::Watch => "watch",
            Self::Pending => "pending",
        }
    }
}

impl fmt::Display for Illegal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "illegal transition in {}: {}",
            self.region.name(),
            self.reason
        )
    }
}

impl std::error::Error for Illegal {}

type Done = Result<(), Illegal>;

/// What a stuck failure raised from a failed local check says; the other stuck failures come from the watch.
const CHECK_STUCK: &str = "check failed";

const fn require(holds: bool, region: Region, reason: &'static str) -> Done {
    if holds {
        Ok(())
    } else {
        Err(Illegal { region, reason })
    }
}

/// The state after `event` at `at` (epoch ms), or why it is not allowed.
///
/// # Errors
///
/// [`Illegal`] when the event does not fit the state of the region it moves.
pub fn step(state: &State, event: &Event, at: u64) -> Result<State, Illegal> {
    let mut next = state.clone();

    match event {
        Event::Hook(hook_event) => hook(&mut next, hook_event, at)?,
        Event::Phase(phase_event) => phase(&mut next, *phase_event)?,
        Event::Check(check_event) => check(&mut next, check_event)?,
        Event::Gh(gh_event) => gh(&mut next, gh_event)?,
        Event::Watch(watch_event) => watch(&mut next, watch_event, at)?,
        Event::Mark(mark_event) => mark(&mut next, mark_event, at)?,
        Event::User(user_event) => user(&mut next, *user_event)?,
    }

    sync_check_stuck(&mut next, at);

    Ok(next)
}

const fn blocker_kind(on: Blocker) -> PendingKind {
    match on {
        Blocker::Permission => PendingKind::Permission,
        Blocker::Question => PendingKind::Question,
        Blocker::Plan => PendingKind::PlanApproval,
    }
}

fn insert_pending(
    next: &mut State,
    kind: PendingKind,
    count: u32,
    at: u64,
    detail: Option<String>,
) {
    let since = next.pending.get(&kind).map_or(at, |old| old.since);
    next.pending.insert(
        kind,
        Pending {
            count,
            since,
            detail,
            from_check: false,
        },
    );
}

fn from_check(state: &State) -> Option<bool> {
    state
        .pending
        .get(&PendingKind::StuckFailure)
        .map(|item| item.from_check)
}

fn clear_blockers(next: &mut State) {
    for kind in [
        PendingKind::Permission,
        PendingKind::Question,
        PendingKind::PlanApproval,
    ] {
        next.pending.remove(&kind);
    }
}

const fn live(agent: &Agent) -> bool {
    matches!(
        agent,
        Agent::Idle | Agent::Working { .. } | Agent::Background | Agent::Blocked { .. }
    )
}

fn hook(next: &mut State, event: &Hook, at: u64) -> Done {
    match event {
        Hook::SessionStart => {
            clear_blockers(next);
            next.agent = Agent::Idle;
        }
        Hook::Working { action } => {
            require(
                !matches!(next.agent, Agent::Blocked { .. } | Agent::Ended { .. }),
                Region::Agent,
                "a blocked or ended agent starts no call",
            )?;
            next.agent = Agent::Working {
                action: action.clone(),
            };
        }
        Hook::Stopped => {
            require(live(&next.agent), Region::Agent, "no live session to stop")?;
            clear_blockers(next);
            next.agent = Agent::Idle;
        }
        Hook::Blocked { on } => {
            require(live(&next.agent), Region::Agent, "no live session to block")?;
            let kept = blocker_kind(*on);

            for kind in [
                PendingKind::Permission,
                PendingKind::Question,
                PendingKind::PlanApproval,
            ] {
                if kind != kept {
                    next.pending.remove(&kind);
                }
            }
            insert_pending(next, kept, 1, at, None);
            next.agent = Agent::Blocked { on: *on };
        }
        Hook::Resumed => {
            require(
                matches!(next.agent, Agent::Blocked { .. }),
                Region::Agent,
                "the agent is not blocked",
            )?;
            clear_blockers(next);
            next.agent = Agent::Working { action: None };
        }
        Hook::Background => {
            require(
                matches!(
                    next.agent,
                    Agent::Idle | Agent::Working { .. } | Agent::Background
                ),
                Region::Agent,
                "background work needs a turn that just ran",
            )?;
            next.agent = Agent::Background;
        }
        Hook::SessionEnd { unsaved } => {
            require(
                !matches!(next.agent, Agent::Ended { .. }),
                Region::Agent,
                "the session already ended",
            )?;
            clear_blockers(next);
            next.agent = Agent::Ended { unsaved: *unsaved };
        }
    }

    Ok(())
}

const fn in_flight(phase: &Phase) -> bool {
    matches!(
        phase,
        Phase::Check {
            run: CheckRun::Queued { .. } | CheckRun::Running { .. }
        }
    )
}

fn phase(next: &mut State, event: PhaseEvent) -> Done {
    match event {
        PhaseEvent::Set(_) | PhaseEvent::Clear if in_flight(&next.phase) => {
            return Err(Illegal {
                region: Region::Phase,
                reason: "a check is in flight",
            });
        }
        PhaseEvent::Set(set) => {
            next.resume = Phase::None;
            next.phase = match set {
                PhaseSet::Planning => Phase::Planning,
                PhaseSet::Implementing => Phase::Implementing,
                PhaseSet::MobReview => Phase::MobReview {
                    run: ReviewRun::Running,
                },
                PhaseSet::Shipping => Phase::Shipping,
            };
        }
        PhaseEvent::Clear => {
            next.resume = Phase::None;
            next.phase = Phase::None;
        }
        PhaseEvent::ReviewFindings { count } => {
            require(
                matches!(next.phase, Phase::MobReview { .. }),
                Region::Phase,
                "no review panel is running",
            )?;
            require(count > 0, Region::Phase, "findings need a count")?;
            next.phase = Phase::MobReview {
                run: ReviewRun::Findings { count },
            };
        }
        PhaseEvent::ReviewClean => {
            require(
                matches!(next.phase, Phase::MobReview { .. }),
                Region::Phase,
                "no review panel is running",
            )?;
            next.phase = Phase::Shipping;
        }
    }

    Ok(())
}

fn check(next: &mut State, event: &CheckEvent) -> Done {
    let running = matches!(
        next.phase,
        Phase::Check {
            run: CheckRun::Running { .. }
        }
    );
    let queued = matches!(
        next.phase,
        Phase::Check {
            run: CheckRun::Queued { .. }
        }
    );

    match event {
        CheckEvent::Queued { ahead } => {
            require(!running, Region::Phase, "a check is already running")?;
            if !matches!(next.phase, Phase::Check { .. }) {
                next.resume = std::mem::take(&mut next.phase);
            }
            next.phase = Phase::Check {
                run: CheckRun::Queued { ahead: *ahead },
            };
        }
        CheckEvent::Started { group } => {
            require(queued, Region::Phase, "no check is queued")?;
            next.phase = Phase::Check {
                run: CheckRun::Running {
                    group: group.clone(),
                },
            };
        }
        CheckEvent::Passed => {
            require(running, Region::Phase, "no check is running")?;
            let held = std::mem::take(&mut next.resume);

            next.phase = if held.is_none() {
                Phase::Implementing
            } else {
                held
            };
        }
        CheckEvent::Failed { group } => {
            require(running, Region::Phase, "no check is running")?;
            next.phase = Phase::Check {
                run: CheckRun::Failed {
                    group: group.clone(),
                },
            };
        }
    }

    Ok(())
}

const fn open_pr(merge: Merge) -> bool {
    matches!(
        merge,
        Merge::Draft
            | Merge::Open
            | Merge::Conflicted
            | Merge::Behind
            | Merge::Mergeable
            | Merge::Queued
    )
}

fn gh(next: &mut State, event: &GhEvent) -> Done {
    match event {
        GhEvent::PrOpened { .. }
        | GhEvent::Ready
        | GhEvent::Conflicted
        | GhEvent::Behind
        | GhEvent::Mergeable
        | GhEvent::MergeQueued
        | GhEvent::Merged
        | GhEvent::Closed => gh_merge(next, event),
        GhEvent::ReviewRequested { .. } | GhEvent::ChangesRequested | GhEvent::Approved => {
            gh_review(next, event)
        }
        GhEvent::Ci(ci_event) => {
            require(open_pr(next.merge), Region::Ci, "no open PR")?;
            next.ci = ci_state(ci_event);
            Ok(())
        }
        GhEvent::Layers { open } => {
            next.layers_open = *open;
            Ok(())
        }
    }
}

fn ci_state(event: &CiEvent) -> Ci {
    match event {
        CiEvent::Queued => Ci::Queued,
        CiEvent::Running { done, total } => Ci::Running {
            done: *done,
            total: *total,
        },
        CiEvent::Failed { failing } => Ci::Failed {
            failing: failing.clone(),
        },
        CiEvent::Green => Ci::Green,
    }
}

/// A PR that is over has no CI or review to speak of, and the watch has nothing left to give up on.
fn settle(next: &mut State) {
    next.ci = Ci::None;
    next.review = Review::None;
    drop_watch_stuck(next);
    if next.watch == Watch::Stuck {
        next.watch = Watch::Watching;
    }
}

fn gh_merge(next: &mut State, event: &GhEvent) -> Done {
    let open = open_pr(next.merge);
    let drafted = next.merge == Merge::Draft;

    match event {
        GhEvent::PrOpened { draft } => {
            require(
                matches!(next.merge, Merge::None | Merge::Merged | Merge::Closed),
                Region::Merge,
                "a PR is already open",
            )?;
            next.merge = if *draft { Merge::Draft } else { Merge::Open };
            next.ci = Ci::None;
            next.review = Review::None;
        }
        GhEvent::Ready => {
            require(drafted, Region::Merge, "the PR is not a draft")?;
            next.merge = Merge::Open;
        }
        GhEvent::Conflicted => {
            require(open, Region::Merge, "no open PR")?;
            next.merge = Merge::Conflicted;
        }
        GhEvent::Behind => {
            require(open, Region::Merge, "no open PR")?;
            next.merge = Merge::Behind;
        }
        GhEvent::Mergeable => {
            require(open && !drafted, Region::Merge, "no ready PR")?;
            next.merge = Merge::Mergeable;
        }
        GhEvent::MergeQueued => {
            require(
                next.merge == Merge::Mergeable,
                Region::Merge,
                "the PR is not mergeable",
            )?;
            next.merge = Merge::Queued;
        }
        GhEvent::Merged => {
            require(open, Region::Merge, "no open PR")?;
            next.merge = Merge::Merged;
            settle(next);
        }
        GhEvent::Closed => {
            require(open, Region::Merge, "no open PR")?;
            next.merge = Merge::Closed;
            settle(next);
        }
        GhEvent::ReviewRequested { .. }
        | GhEvent::ChangesRequested
        | GhEvent::Approved
        | GhEvent::Ci(_)
        | GhEvent::Layers { .. } => {}
    }

    Ok(())
}

fn gh_review(next: &mut State, event: &GhEvent) -> Done {
    require(open_pr(next.merge), Region::Review, "no open PR")?;

    match event {
        GhEvent::ReviewRequested { who } => {
            require(
                next.merge != Merge::Draft,
                Region::Review,
                "a draft has no reviewers",
            )?;
            next.review = Review::Awaiting { who: who.clone() };
        }
        GhEvent::ChangesRequested => next.review = Review::ChangesRequested,
        GhEvent::Approved => next.review = Review::Approved,
        GhEvent::PrOpened { .. }
        | GhEvent::Ready
        | GhEvent::Ci(_)
        | GhEvent::Conflicted
        | GhEvent::Behind
        | GhEvent::Mergeable
        | GhEvent::MergeQueued
        | GhEvent::Merged
        | GhEvent::Closed
        | GhEvent::Layers { .. } => {}
    }

    Ok(())
}

fn drop_watch_stuck(next: &mut State) {
    if from_check(next) != Some(true) {
        next.pending.remove(&PendingKind::StuckFailure);
    }
}

fn watch(next: &mut State, event: &WatchEvent, at: u64) -> Done {
    match event {
        WatchEvent::Enrolled => {
            require(next.watch == Watch::Off, Region::Watch, "already watched")?;
            next.watch = Watch::Watching;
        }
        WatchEvent::Paused => {
            require(
                matches!(next.watch, Watch::Watching | Watch::Stuck),
                Region::Watch,
                "not watching",
            )?;
            if next.watch == Watch::Stuck {
                drop_watch_stuck(next);
            }
            next.watch = Watch::Paused;
        }
        WatchEvent::Resumed => {
            require(next.watch == Watch::Paused, Region::Watch, "not paused")?;
            next.watch = Watch::Watching;
        }
        WatchEvent::Nudged => {
            require(next.watch == Watch::Watching, Region::Watch, "not watching")?;
        }
        WatchEvent::Exhausted { what } => {
            require(next.watch == Watch::Watching, Region::Watch, "not watching")?;
            next.watch = Watch::Stuck;
            insert_pending(next, PendingKind::StuckFailure, 1, at, Some(what.clone()));
        }
        WatchEvent::Recovered => {
            require(next.watch == Watch::Stuck, Region::Watch, "not stuck")?;
            next.watch = Watch::Watching;
            drop_watch_stuck(next);
        }
        WatchEvent::Dropped => {
            require(next.watch != Watch::Off, Region::Watch, "not watched")?;
            next.watch = Watch::Off;
            drop_watch_stuck(next);
        }
    }

    Ok(())
}

const fn marked_by_user(kind: PendingKind) -> bool {
    matches!(
        kind,
        PendingKind::Request | PendingKind::CommentApproval | PendingKind::ReviewToRead
    )
}

fn mark(next: &mut State, event: &MarkEvent, at: u64) -> Done {
    let MarkEvent::Set {
        kind,
        count,
        detail,
    } = event;

    require(
        marked_by_user(*kind),
        Region::Pending,
        "this kind is not set by a mark",
    )?;

    if *count == 0 {
        next.pending.remove(kind);
    } else {
        insert_pending(next, *kind, *count, at, detail.clone());
    }

    Ok(())
}

fn user(next: &mut State, event: UserEvent) -> Done {
    let UserEvent::Resolved { kind } = event;
    let by_check = kind == PendingKind::StuckFailure && from_check(next) == Some(true);

    require(
        marked_by_user(kind) || kind == PendingKind::StuckFailure,
        Region::Pending,
        "the hook resolves this kind",
    )?;
    require(
        !by_check,
        Region::Pending,
        "a failed check clears when it is fixed",
    )?;
    require(
        next.pending.remove(&kind).is_some(),
        Region::Pending,
        "nothing of this kind is pending",
    )
}

/// A failed local check nobody is fixing is a stuck failure; one the agent is working on is not.
fn sync_check_stuck(next: &mut State, at: u64) {
    let group = match &next.phase {
        Phase::Check {
            run: CheckRun::Failed { group },
        } => Some(group.clone()),
        Phase::None
        | Phase::Planning
        | Phase::Implementing
        | Phase::Check { .. }
        | Phase::MobReview { .. }
        | Phase::Shipping => None,
    };
    let nobody = matches!(
        next.agent,
        Agent::NoSession | Agent::Idle | Agent::Background | Agent::Ended { .. }
    );
    let existing_is_check = from_check(next);

    match (group, nobody, existing_is_check) {
        (Some(failed), true, None | Some(true)) => {
            let text = failed.map_or_else(
                || CHECK_STUCK.to_owned(),
                |name| format!("{CHECK_STUCK} · {name}"),
            );
            insert_pending(next, PendingKind::StuckFailure, 1, at, Some(text));
            if let Some(item) = next.pending.get_mut(&PendingKind::StuckFailure) {
                item.from_check = true;
            }
        }
        (None, _, Some(true)) | (Some(_), false, Some(true)) => {
            next.pending.remove(&PendingKind::StuckFailure);
        }
        _ => {}
    }
}
