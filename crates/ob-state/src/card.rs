//! The headline and chips of a card, derived from a state.

use serde::{Deserialize, Serialize};

use crate::group::check_name;
use crate::model::{
    Agent, CheckRun, Ci, Merge, Pending, PendingKind, Phase, Review, ReviewRun, State, Watch,
};
use crate::registry::{Class, Registry};

/// One drawn item: a headline or a chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub key: String,
    pub class: Class,
    /// The glyph's name in the pane icon table.
    pub glyph: String,
    /// The colour's name.
    pub color: String,
    pub text: String,
}

/// What a card shows of a state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// The one thing the card is about.
    pub headline: Line,
    /// Every other active region, in priority order.
    pub chips: Vec<Line>,
}

struct Item {
    key: &'static str,
    count: u32,
    detail: Option<String>,
}

const fn item(key: &'static str) -> Item {
    Item {
        key,
        count: 1,
        detail: None,
    }
}

const fn with_detail(key: &'static str, detail: Option<String>) -> Item {
    Item {
        key,
        count: 1,
        detail,
    }
}

const fn pending_key(kind: PendingKind) -> &'static str {
    match kind {
        PendingKind::Login => "pending.login",
        PendingKind::Permission => "pending.permission",
        PendingKind::Question => "pending.question",
        PendingKind::PlanApproval => "pending.plan",
        PendingKind::Request => "pending.request",
        PendingKind::CommentApproval => "pending.comments",
        PendingKind::ReviewToRead => "pending.review",
        PendingKind::StuckFailure => "pending.stuck",
    }
}

fn ordinal(place: u32) -> String {
    let suffix = match (place % 10, place % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };

    format!("{place}{suffix}")
}

const fn phase_word(phase: &Phase) -> Option<&'static str> {
    match phase {
        Phase::None => None,
        Phase::Planning => Some("plan"),
        Phase::Implementing => Some("implement"),
        Phase::Check {
            run: CheckRun::Failed { .. },
        } => Some("check:fix"),
        Phase::Check { .. } => Some("check"),
        Phase::MobReview {
            run: ReviewRun::Findings { .. },
        } => Some("review:fix"),
        Phase::MobReview {
            run: ReviewRun::Running,
        } => Some("review"),
        Phase::Shipping => Some("ship"),
    }
}

fn agent_items(state: &State) -> Vec<Item> {
    match &state.agent {
        Agent::NoSession => vec![item("rest.nosession")],
        Agent::Idle => vec![item("rest.idle")],
        Agent::Background => vec![item("run.background")],
        Agent::Blocked { .. } => Vec::new(),
        Agent::Ended { unsaved: true } => vec![item("failure.unsaved")],
        Agent::Ended { unsaved: false } => vec![item("rest.ended")],
        Agent::Working { action } if check_name(action.as_deref()).is_some() => {
            // the check queue's own item says more, when there is one
            let listed = matches!(
                state.phase,
                Phase::Check {
                    run: CheckRun::Queued { .. } | CheckRun::Running { .. }
                }
            );
            let name = check_name(action.as_deref()).map(str::to_owned);

            (!listed)
                .then(|| with_detail("run.check", name))
                .into_iter()
                .collect()
        }
        Agent::Working { action } => {
            let text = [phase_word(&state.phase), action.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(":");

            vec![with_detail(
                "run.working",
                (!text.is_empty()).then_some(text),
            )]
        }
    }
}

fn pending_items(state: &State) -> Vec<Item> {
    state
        .pending
        .iter()
        .map(|(kind, Pending { count, detail, .. })| Item {
            key: pending_key(*kind),
            count: *count,
            detail: detail.clone(),
        })
        .collect()
}

/// Whether something is under way for the workspace: the agent, its background shells, a local check or CI.
const fn under_way(state: &State) -> bool {
    matches!(state.agent, Agent::Working { .. } | Agent::Background)
        || matches!(
            state.phase,
            Phase::Check {
                run: CheckRun::Queued { .. } | CheckRun::Running { .. }
            }
        )
        || matches!(state.ci, Ci::Queued | Ci::Running { .. })
}

/// Whether the agent has stopped and nothing is running or queued for it.
#[must_use]
pub const fn at_rest(state: &State) -> bool {
    matches!(
        state.agent,
        Agent::NoSession | Agent::Idle | Agent::Ended { .. }
    ) && !under_way(state)
        && !matches!(
            state.phase,
            Phase::MobReview {
                run: ReviewRun::Running
            }
        )
        && !matches!(state.merge, Merge::Queued)
}

/// A failure is its own item while nobody works on it, and a running one while the agent does. A failed CI or a conflict
/// also waits while anything else is under way. Requested changes are a failure only at rest.
fn failure_items(state: &State) -> Vec<Item> {
    let working = matches!(state.agent, Agent::Working { .. });
    let busy = under_way(state);
    let pick = |demote: bool, own: &'static str, demoted: &'static str| {
        if demote { demoted } else { own }
    };
    let mut items = Vec::new();

    if let Ci::Failed { failing } = &state.ci {
        items.push(with_detail(
            pick(busy, "failure.ci", "fixing.ci"),
            (!failing.is_empty()).then(|| failing.join(", ")),
        ));
    }
    if state.merge == Merge::Conflicted {
        items.push(item(pick(busy, "failure.conflict", "fixing.conflict")));
    }
    if state.review == Review::ChangesRequested && (working || at_rest(state)) {
        items.push(item(pick(working, "failure.changes", "fixing.changes")));
    }
    if let Phase::Check {
        run: CheckRun::Failed { group },
    } = &state.phase
        && working
    {
        items.push(with_detail("fixing.check", group.clone()));
    }

    items
}

fn progress_items(state: &State) -> Vec<Item> {
    let mut items = Vec::new();

    match &state.phase {
        Phase::Check {
            run: CheckRun::Queued { ahead },
        } => {
            items.push(with_detail(
                "wait.check",
                (*ahead > 0).then(|| ordinal(ahead.saturating_add(1))),
            ));
        }
        Phase::Check {
            run: CheckRun::Running { group },
        } => items.push(with_detail("run.check", group.clone())),
        Phase::MobReview {
            run: ReviewRun::Running,
        } => items.push(item("run.review")),
        Phase::None
        | Phase::Planning
        | Phase::Implementing
        | Phase::Check { .. }
        | Phase::MobReview { .. }
        | Phase::Shipping => {}
    }

    match &state.ci {
        Ci::Queued => items.push(item("wait.ci")),
        Ci::Running { done, total } => {
            items.push(with_detail(
                "run.ci",
                (*total > 0).then(|| format!("{done}/{total}")),
            ));
        }
        Ci::Green => items.push(item("rest.ci-green")),
        Ci::None | Ci::Failed { .. } => {}
    }

    items
}

fn remote_items(state: &State) -> Vec<Item> {
    let mut items = Vec::new();

    match &state.review {
        Review::Awaiting { who } => items.push(with_detail("wait.reviewer", who.clone())),
        Review::Approved => items.push(item("rest.approved")),
        Review::ChangesRequested
            if !matches!(state.agent, Agent::Working { .. }) && !at_rest(state) =>
        {
            items.push(item("rest.changes"));
        }
        Review::None | Review::ChangesRequested => {}
    }

    match state.merge {
        Merge::Draft => items.push(item("wait.draft")),
        Merge::Mergeable => items.push(item("ready.mergeable")),
        Merge::Queued => items.push(item("wait.merge-queue")),
        Merge::Merged => items.push(item("rest.merged")),
        Merge::Closed => items.push(item("rest.closed")),
        Merge::None | Merge::Open | Merge::Conflicted | Merge::Behind => {}
    }

    match state.watch {
        Watch::Watching => items.push(item("rest.watching")),
        Watch::Paused => items.push(item("rest.paused")),
        Watch::Off | Watch::Stuck => {}
    }

    if state.layers_open > 0 {
        items.push(Item {
            key: "rest.layers",
            count: state.layers_open,
            detail: None,
        });
    }

    items
}

fn text_of(label: &str, found: &Item) -> String {
    let words = label
        .replace("{count}", &found.count.to_string())
        .replace("{s}", if found.count == 1 { "" } else { "s" });

    found
        .detail
        .as_ref()
        .map_or_else(|| words.clone(), |detail| format!("{words} · {detail}"))
}

fn line_of(registry: &Registry, found: &Item) -> (usize, Line) {
    registry.find(found.key).map_or_else(
        || {
            let line = Line {
                key: found.key.to_owned(),
                class: Class::Rest,
                glyph: "Unknown".to_owned(),
                color: "grey".to_owned(),
                text: text_of(found.key, found),
            };

            (usize::MAX, line)
        },
        |(rank, row)| {
            let line = Line {
                key: row.key.clone(),
                class: row.class,
                glyph: row.glyph.clone(),
                color: row.color.clone(),
                text: text_of(&row.label, found),
            };

            (rank, line)
        },
    )
}

/// The card of `state`: the first item by class then rank leads, the others are chips. The priority is the registry's
/// row order within a class and `Class` between classes.
#[must_use]
pub fn card(state: &State, registry: &Registry) -> Card {
    let mut found = pending_items(state);
    found.extend(failure_items(state));
    found.extend(agent_items(state));
    found.extend(progress_items(state));
    found.extend(remote_items(state));

    let mut lines: Vec<(Class, usize, Line)> = found
        .iter()
        .map(|each| {
            let (rank, line) = line_of(registry, each);

            (line.class, rank, line)
        })
        .collect();
    lines.sort_by_key(|(class, rank, _)| (*class, *rank));

    // nobody is fixing yet: what is being waited on leads over a demoted failure
    if lines
        .first()
        .is_some_and(|(_, _, line)| line.key.starts_with("fixing."))
        && let Some(at) = lines.iter().position(|(_, _, line)| {
            matches!(line.key.as_str(), "run.check" | "wait.check" | "wait.ci")
        })
    {
        let check = lines.remove(at);
        lines.insert(0, check);
    }

    let mut ordered = lines.into_iter().map(|(_, _, line)| line);
    let headline = ordered
        .next()
        .unwrap_or_else(|| line_of(registry, &item("rest.nosession")).1);

    Card {
        headline,
        chips: ordered.collect(),
    }
}
