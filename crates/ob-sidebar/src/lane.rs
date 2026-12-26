//! The group a card sits in: `ob_state`'s grouping over the card the server sent, plus what only
//! the sidebar knows (a failed read, a kept merge, a stalled stop, a local review waiting).

use ob_proto::agent::AgentState;
use ob_state::{Block, Flags, Group, GroupFacts, Rank, busy_headline, rank_of};

use crate::entry::{Entry, Finish, Section};

/// The divided groups of the Workspaces frame: a group of the state machine, or the review environments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Group(Group),
    Reviews,
}

impl Lane {
    /// The group's name as it heads the frame.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Group(group) => group.label(),
            Self::Reviews => ob_state::REVIEWS,
        }
    }

    pub(crate) const fn decorator_value(self) -> &'static str {
        match self {
            Self::Group(Group::BurningTokens) => "Burning Tokens",
            Self::Group(Group::WaitingForInput) => "Waiting for input",
            Self::Group(_) | Self::Reviews => self.label(),
        }
    }
}

/// Whether the agent is at rest.
pub(crate) const fn is_resting(state: Option<&AgentState>) -> bool {
    matches!(
        state,
        Some(AgentState::Empty | AgentState::Idle | AgentState::Done | AgentState::End)
    )
}

/// The agent's start in epoch ms; a fractional or negative one reads as none.
fn epoch(entry: &Entry) -> Option<u64> {
    entry
        .since
        .filter(|since| *since >= 0.0)
        .and_then(|since| format!("{since:.0}").parse().ok())
}

/// The rank of `entry` in the list; none for an orchestration tab or a review environment.
#[must_use]
pub(crate) fn rank_of_entry(entry: &Entry) -> Option<Rank> {
    if matches!(entry.section, Section::Orchestration | Section::Reviews) {
        return None;
    }

    let since = epoch(entry);
    let mut pending: Vec<(&str, u64)> = entry.card.as_ref().map_or_else(Vec::new, |card| {
        card.pending
            .iter()
            .map(|item| (item.kind.as_str(), item.since))
            .collect()
    });
    let at = since.unwrap_or(0);
    let blocked = entry
        .blocked
        .as_deref()
        .is_some_and(|text| !text.is_empty());

    let flags = Flags {
        stuck: entry.failed()
            || blocked
            || entry.marks.unsaved
            || entry.finish == Some(Finish::Stalled),
        checks: entry.checks.is_some(),
        review_to_read: entry.section == Section::LocalReview,
    };

    pending.extend(flags.pending(at));

    let headline = match (&entry.card, &entry.state) {
        (Some(card), _) => card.headline.key.as_str(),
        (None, Some(AgentState::Busy)) => busy_headline(entry.action.as_deref()),
        (None, Some(AgentState::Waiting)) => {
            pending.push(("question", at));
            ""
        }
        (None, _) => "",
    };

    Some(rank_of(&GroupFacts {
        headline,
        pending: &pending,
        since,
        iceboxed: false,
        removing: false,
        cleanup_marked: entry.cleanup.is_some(),
    }))
}

/// Whether the agent wants you: its group is in the needs-you block.
#[must_use]
pub fn wants_you(entry: &Entry) -> bool {
    rank_of_entry(entry).is_some_and(|rank| rank.group.block() == Block::NeedsYou)
}

/// The group `entry` sits in; none for an orchestration tab.
#[must_use]
pub fn group_key(entry: &Entry) -> Option<&'static str> {
    match lane_of(entry)? {
        Lane::Group(group) => Some(group.key()),
        Lane::Reviews => None,
    }
}

/// The lane `entry` sits in.
#[must_use]
pub fn lane_of(entry: &Entry) -> Option<Lane> {
    match entry.section {
        Section::Orchestration => None,
        Section::Reviews => Some(Lane::Reviews),
        Section::Workspaces | Section::LocalReview | Section::Watching => {
            rank_of_entry(entry).map(|rank| Lane::Group(rank.group))
        }
    }
}
