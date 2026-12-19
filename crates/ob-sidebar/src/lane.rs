//! The group a card sits in (`laneOf`, `wantsYou` of `src/sidebar.ts`).

use ob_proto::agent::AgentState;
use ob_proto::gui::StateCard;

use crate::entry::{Entry, Finish, Section};

/// The divided groups of the Workspaces frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Waiting,
    Checking,
    Watching,
    Working,
    NeedsYou,
    LocalReview,
    Stopped,
    Reviews,
}

impl Lane {
    /// The group's name as it heads the frame.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Checking => "checking",
            Self::Watching => "watching",
            Self::Working => "working",
            Self::NeedsYou => "needs you",
            Self::LocalReview => "awaiting local review",
            Self::Stopped => "stopped",
            Self::Reviews => "reviews",
        }
    }

    /// The groups top to bottom.
    pub(crate) const ORDER: [Self; 8] = [
        Self::Waiting,
        Self::Checking,
        Self::Watching,
        Self::Working,
        Self::NeedsYou,
        Self::LocalReview,
        Self::Stopped,
        Self::Reviews,
    ];
}

/// The group the server's card puts a workspace in (`cardLane` of `src/state-card.ts`).
fn card_lane(card: &StateCard) -> Lane {
    let key = card.headline.key.as_str();
    let class = card.headline.class.as_str();

    if class == "pending" || class == "failure" {
        Lane::NeedsYou
    } else if key == "run.check" {
        Lane::Checking
    } else if key == "wait.check" {
        Lane::Waiting
    } else if class == "running" {
        Lane::Working
    } else if class == "waiting" || key == "rest.watching" || key == "rest.merged" {
        Lane::Watching
    } else {
        Lane::Stopped
    }
}

/// Whether the agent is at rest (`isResting` of `src/watch.ts`).
pub(crate) const fn is_resting(state: Option<&AgentState>) -> bool {
    matches!(
        state,
        Some(AgentState::Empty | AgentState::Idle | AgentState::Done | AgentState::End)
    )
}

fn rests_in_local_review(entry: &Entry) -> bool {
    entry.section == Section::LocalReview && is_resting(entry.state.as_ref())
}

/// Whether the agent wants you: its card heads with something pending or failing, or it stopped with work left. A card in
/// local review rests there.
#[must_use]
pub fn wants_you(entry: &Entry) -> bool {
    if rests_in_local_review(entry) {
        return false;
    }

    entry.finish == Some(Finish::Stalled)
        || entry
            .card
            .as_ref()
            .is_some_and(|card| card_lane(card) == Lane::NeedsYou)
}

/// The group `entry` sits in; none for an orchestration tab.
///
/// What wants you comes first, then the card's own group; a watched workspace that is working or stopped stays under
/// Watching. A card the server has not sent sits with the stopped.
#[must_use]
pub fn lane_of(entry: &Entry) -> Option<Lane> {
    if entry.section == Section::Orchestration {
        return None;
    }

    if entry.section == Section::Reviews {
        return Some(Lane::Reviews);
    }

    let flagged = entry.failed()
        || entry
            .blocked
            .as_deref()
            .is_some_and(|text| !text.is_empty());

    if flagged || entry.marks.unsaved {
        return Some(Lane::NeedsYou);
    }

    if rests_in_local_review(entry) {
        return Some(Lane::LocalReview);
    }

    if wants_you(entry) {
        return Some(Lane::NeedsYou);
    }

    let lane = entry.card.as_ref().map_or(Lane::Stopped, card_lane);

    Some(
        if entry.section == Section::Watching && matches!(lane, Lane::Working | Lane::Stopped) {
            Lane::Watching
        } else {
            lane
        },
    )
}
