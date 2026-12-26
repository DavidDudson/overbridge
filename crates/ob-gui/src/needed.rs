//! What needs you, in the order the key and the top-bar panel take it: agents, then your pull requests to merge, then
//! reviews asked of you.

use std::collections::HashSet;

use ob_gui_api::Card;
use ob_proto::gui::PrRow;
use ob_state::{Block, Group, Rank};

use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Agents,
    Mergeable,
    Reviews,
}

impl Section {
    pub(crate) const ALL: [Self; 3] = [Self::Agents, Self::Mergeable, Self::Reviews];

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::Mergeable => "PRs to merge",
            Self::Reviews => "Reviews",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Spot {
    Orchestrator,
    Workspace(String),
    Url(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Needed {
    pub(crate) section: Section,
    pub(crate) target: Spot,
    pub(crate) icon: Lucide,
    pub(crate) title: String,
    pub(crate) detail: String,
}

impl Needed {
    /// The same thing to do, though what it says may have changed.
    fn same(&self, other: &Self) -> bool {
        (self.section, &self.target, &self.title) == (other.section, &other.target, &other.title)
    }
}

/// The panel and the key's place in the list.
#[derive(Debug, Default)]
pub(crate) struct Menu {
    pub(crate) open: bool,
    /// The press that closes from outside lands on the button too, which would reopen it.
    pub(crate) over_button: bool,
    /// What the key opened last.
    pub(crate) last: Option<Needed>,
}

/// What the list is made of.
pub(crate) struct Sources<'a> {
    pub(crate) cards: &'a [Card],
    /// The orchestrator's pending question.
    pub(crate) question: Option<&'a str>,
    pub(crate) ready: Vec<&'a PrRow>,
    pub(crate) gated: Vec<(&'a str, u64)>,
    pub(crate) reviews: Vec<&'a PrRow>,
}

fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

fn claims(card: &Card, repo: &str, number: u64) -> bool {
    card.claims
        .iter()
        .any(|claim| short(&claim.repo) == short(repo) && claim.pr == Some(number))
}

fn group_of(card: &Card) -> Option<Group> {
    card.group.as_deref().and_then(Group::from_key)
}

/// A local review to read shares its group with a mergeable PR.
fn mergeable(card: &Card) -> bool {
    group_of(card) == Some(Group::ReviewReady)
        && card.face.progress.as_ref().is_some_and(|bar| bar.mergeable)
}

const fn icon_of(group: Group) -> Lucide {
    match group {
        Group::CommentProposals | Group::ChangesRequested => Lucide::MessageSquare,
        Group::WaitingForInput => Lucide::CircleQuestionMark,
        Group::PlanToApprove | Group::ReviewReady => Lucide::FileDiff,
        Group::Requests => Lucide::OctagonAlert,
        Group::CiFailing => Lucide::CircleX,
        Group::Conflict => Lucide::GitMerge,
        Group::Stuck
        | Group::BurningTokens
        | Group::WaitingOnChecks
        | Group::WaitingOnOthers
        | Group::Idle
        | Group::Done
        | Group::Iceboxed => Lucide::TriangleAlert,
    }
}

fn of_card(card: &Card, section: Section, icon: Lucide, detail: Option<&String>) -> Needed {
    Needed {
        section,
        target: Spot::Workspace(card.ws.clone()),
        icon,
        title: card.face.item.clone().unwrap_or_else(|| card.ws.clone()),
        detail: detail
            .or(card.face.title.as_ref())
            .cloned()
            .unwrap_or_default(),
    }
}

fn agents<'a>(sources: &Sources<'a>) -> impl Iterator<Item = Needed> + 'a {
    let question = sources.question.map(|text| Needed {
        section: Section::Agents,
        target: Spot::Orchestrator,
        icon: Lucide::CircleQuestionMark,
        title: "Orchestrator".to_owned(),
        detail: text.to_owned(),
    });
    let mut waiting: Vec<(Rank, &Card)> = sources
        .cards
        .iter()
        .filter(|card| !mergeable(card))
        .filter_map(|card| {
            let group = group_of(card).filter(|group| group.block() == Block::NeedsYou)?;
            let since = card.waiting_since.unwrap_or(u64::MAX);

            Some((Rank { group, since }, card))
        })
        .collect();
    waiting.sort_by(|(one, left), (two, right)| one.cmp(two).then_with(|| left.ws.cmp(&right.ws)));

    question
        .into_iter()
        .chain(waiting.into_iter().map(|(rank, card)| {
            let says = card.face.ask.as_ref().or(card.face.detail.as_ref());

            of_card(card, Section::Agents, icon_of(rank.group), says)
        }))
}

fn merges(sources: &Sources<'_>) -> Vec<Needed> {
    let listed: Vec<&Card> = sources
        .cards
        .iter()
        .filter(|card| mergeable(card))
        .filter(|card| {
            !sources
                .gated
                .iter()
                .any(|(repo, number)| claims(card, repo, *number))
        })
        .collect();
    let shown: HashSet<&str> = listed.iter().map(|card| card.ws.as_str()).collect();
    let rows = sources.ready.iter().filter_map(|pr| {
        let holder = sources
            .cards
            .iter()
            .find(|card| claims(card, &pr.repo, pr.number));
        if holder.is_some_and(|card| shown.contains(card.ws.as_str())) {
            return None;
        }

        Some(Needed {
            section: Section::Mergeable,
            target: holder.map_or_else(
                || Spot::Url(pr.url.clone()),
                |card| Spot::Workspace(card.ws.clone()),
            ),
            icon: Lucide::GitMerge,
            title: format!("{}#{}", short(&pr.repo), pr.number),
            detail: pr.title.clone(),
        })
    });

    listed
        .iter()
        .map(|card| of_card(card, Section::Mergeable, Lucide::GitMerge, None))
        .chain(rows)
        .collect()
}

/// A review workspace the list does not hold cannot be opened, so its PR opens instead.
fn review(pr: &PrRow, cards: &[Card]) -> Needed {
    Needed {
        section: Section::Reviews,
        target: pr
            .review
            .as_ref()
            .map(|env| env.ws.as_str())
            .filter(|ws| cards.iter().any(|card| card.ws == *ws))
            .map_or_else(
                || Spot::Url(pr.url.clone()),
                |ws| Spot::Workspace(ws.to_owned()),
            ),
        icon: Lucide::GitPullRequest,
        title: format!("{}#{}", short(&pr.repo), pr.number),
        detail: pr.title.clone(),
    }
}

/// Every item, first the one to do first.
pub(crate) fn needed(sources: &Sources<'_>) -> Vec<Needed> {
    agents(sources)
        .chain(merges(sources))
        .chain(sources.reviews.iter().map(|pr| review(pr, sources.cards)))
        .collect()
}

/// The one a key press opens: the first, or the one after the last it opened.
pub(crate) fn after<'a>(items: &'a [Needed], last: Option<&Needed>) -> Option<&'a Needed> {
    let at = last
        .and_then(|last| items.iter().position(|item| item.same(last)))
        .and_then(|at| at.saturating_add(1).checked_rem(items.len()))
        .unwrap_or_default();

    items.get(at)
}
