//! ob-proto's `gui` models, read from the server, turned into the cards of `ob-gui-api`.

use ob_gui_api::{
    Activity, ArmadaHead, Card, CheckResult, Ci, Claim, ClaimJobs, Command, ContextUse, Face,
    LastTurn, LimitRisk, LimitWindow, Listing, MainCheck, MainCi, MainState, Priority, Progress,
    ServerFacts, StateLook, Tallies, Target, TaskTally, Token,
};
use ob_gui_views::{header_job, step_list};
use ob_proto::gui::{
    GroupLook, MainCheckResult, MainCiState, Prs, RepoClaim, RowDecor, Sidebar, SidebarDecorator,
    SidebarRow, Top,
};
use std::collections::{BTreeMap, BTreeSet};

use ob_state::{Block, Group, REVIEWS, Rank, natural, order};

use crate::state_plate::PlateState;
use crate::top_view::color_token;

/// In the server's order; `arranged` puts them in list order.
pub(crate) fn cards(sidebar: &Sidebar, prs: Option<&Prs>) -> Vec<Card> {
    let titles: BTreeMap<&str, &str> = sidebar
        .workspaces
        .iter()
        .filter_map(|row| Some((row.ws.as_str(), row.title.as_deref()?)))
        .collect();

    sidebar
        .workspaces
        .iter()
        .map(|row| card(row, prs, &sidebar.groups, &titles))
        .collect()
}

pub(crate) fn needs_you(sidebar: &Sidebar) -> BTreeSet<String> {
    sidebar
        .workspaces
        .iter()
        .filter(|row| {
            row.group
                .as_deref()
                .and_then(Group::from_key)
                .is_some_and(|group| group.waits_on_user(logged_out(row)))
        })
        .flat_map(|row| [row.item_url.clone(), row.item.clone()])
        .flatten()
        .collect()
}

pub(crate) fn server_facts(sidebar: &Sidebar) -> ServerFacts {
    let window = |read: ob_proto::gui::LimitWindow| LimitWindow {
        pct: read.pct,
        resets_at: read.resets_at,
        risk: read.risk.and_then(|risk| match risk {
            ob_proto::gui::LimitRisk::Low => Some(LimitRisk::Low),
            ob_proto::gui::LimitRisk::Medium => Some(LimitRisk::Medium),
            ob_proto::gui::LimitRisk::High => Some(LimitRisk::High),
            ob_proto::gui::LimitRisk::Unknown => None,
        }),
        projected: read.projected,
    };

    ServerFacts {
        version: sidebar.server_version.clone(),
        five_hour: sidebar
            .limits
            .and_then(|limits| limits.five_hour)
            .map(window),
        weekly: sidebar.limits.and_then(|limits| limits.weekly).map(window),
        mains: sidebar.mains.iter().filter_map(main_ci).collect(),
    }
}

pub(crate) fn main_ci(read: &ob_proto::gui::MainCi) -> Option<MainCi> {
    let state = match read.state {
        MainCiState::Passing => MainState::Passing,
        MainCiState::Failing => MainState::Failing,
        MainCiState::Running => MainState::Running,
        MainCiState::Unknown => return None,
    };

    Some(MainCi {
        repo: read.repo.clone(),
        state,
        branch: read.branch.clone(),
        head: read.head.clone(),
        url: read.url.clone(),
        at: read.at,
        checks: read.checks.iter().filter_map(main_check).collect(),
        unread: read.unread.unwrap_or_default(),
    })
}

fn main_check(read: &ob_proto::gui::MainCheck) -> Option<MainCheck> {
    let result = match read.result {
        MainCheckResult::Passed => CheckResult::Passed,
        MainCheckResult::Failed => CheckResult::Failed,
        MainCheckResult::Running => CheckResult::Running,
        MainCheckResult::Skipped => CheckResult::Skipped,
        MainCheckResult::Unknown => return None,
    };

    Some(MainCheck {
        name: read.name.clone(),
        workflow: read.workflow.clone(),
        result,
        started_at: read.started_at,
        completed_at: read.completed_at,
        url: read.url.clone(),
        needs: read.needs.clone(),
    })
}

/// None for no group or one this build does not know.
fn block_of(group: Option<&str>) -> Option<String> {
    group
        .and_then(Group::from_key)
        .map(|found| found.label().to_owned())
}

/// The sections open at start: each group that needs the user.
pub(crate) fn first_open() -> impl Iterator<Item = &'static str> {
    Group::ALL
        .into_iter()
        .filter(|group| group.block() == Block::NeedsYou)
        .map(Group::label)
}

pub(crate) fn opens_first(section: &str) -> bool {
    first_open().any(|open| open == section)
}

pub(crate) fn block_name(block: &str) -> String {
    let mut letters = block.chars();

    letters
        .next()
        .map_or_default(|first| first.to_uppercase().chain(letters).collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Badge {
    pub(crate) group: Group,
    pub(crate) names: Vec<String>,
    pub(crate) look: StateLook,
}

impl Badge {
    pub(crate) fn label(&self) -> &str {
        self.look
            .label
            .as_deref()
            .unwrap_or_else(|| self.group.label())
    }

    pub(crate) fn ink(&self) -> Token {
        self.look
            .ink
            .unwrap_or_else(|| PlateState::of(self.group).ink())
    }
}

/// What the config changes of a state head, found by the head's compiled-in name; a decorator's head has none.
pub(crate) fn head_look<'a>(cards: impl IntoIterator<Item = &'a Card>, block: &str) -> StateLook {
    cards
        .into_iter()
        .filter(|card| card.block.as_deref() == Some(block))
        .find(|card| {
            card.group
                .as_deref()
                .and_then(Group::from_key)
                .is_some_and(|group| group.label() == block)
        })
        .map_or_else(StateLook::default, |card| card.face.state_look.clone())
}

/// One badge per state among the block's cards, in list order.
pub(crate) fn badges<'a>(cards: impl IntoIterator<Item = &'a Card>, block: &str) -> Vec<Badge> {
    let mut states: BTreeMap<Group, Badge> = BTreeMap::new();

    for card in cards {
        let inside = card.block.as_deref() == Some(block);

        if let Some(group) = card
            .group
            .as_deref()
            .filter(|_| inside)
            .and_then(Group::from_key)
        {
            count(&mut states, group, card);
        }
    }

    states.into_values().collect()
}

fn count(states: &mut BTreeMap<Group, Badge>, group: Group, card: &Card) {
    states
        .entry(group)
        .or_insert_with(|| Badge {
            group,
            names: Vec::new(),
            look: card.face.state_look.clone(),
        })
        .names
        .push(card.ws.clone());
}

pub(crate) struct Rail<'a> {
    /// A plate per card that needs the user, or has no block, with the number Alt opens it by; frozen cards take none.
    pub(crate) plates: Vec<(&'a Card, Option<usize>)>,
    /// In list order.
    pub(crate) rest: Vec<(&'a str, Vec<Badge>)>,
}

/// The reviews on Reviews, else Fleet's cards outside an armada. Numbers count every card, listed or not, as Alt does.
pub(crate) fn rail<'a>(cards: &'a [Card], armadas: &[ArmadaHead], listing: Listing) -> Rail<'a> {
    let kind = match listing {
        Listing::Reviews => Listing::Reviews,
        Listing::All | Listing::Own | Listing::Nothing => Listing::Own,
    };
    let mut number = 0_usize;
    let mut plates = Vec::new();
    let mut states: BTreeMap<Group, Badge> = BTreeMap::new();

    for card in cards {
        let taken = (!card.iceboxed).then(|| {
            number = number.saturating_add(1);
            number
        });
        if !kind.admits(card) || armadas.iter().any(|head| head.members.contains(&card.ws)) {
            continue;
        }
        // By the card's state, not its heading: a decorator's grouping renames `block`.
        match card.group.as_deref().and_then(Group::from_key) {
            Some(group) if !group.waits_on_user(card.face.logged_out) => {
                count(&mut states, group, card);
            }
            // Alt reaches 1 to 9 only, and the plate has room for one digit.
            Some(_) | None => plates.push((card, taken.filter(|number| *number <= 9))),
        }
    }

    Rail {
        plates,
        rest: by_block(states),
    }
}

fn by_block(states: BTreeMap<Group, Badge>) -> Vec<(&'static str, Vec<Badge>)> {
    let mut blocks: Vec<(&str, Vec<Badge>)> = Vec::new();

    for (group, badge) in states {
        let block = group.block().label();
        match blocks.last_mut() {
            Some((last, badges)) if *last == block => badges.push(badge),
            Some(_) | None => blocks.push((block, vec![badge])),
        }
    }

    blocks
}

fn rank(card: &Card) -> Option<Rank> {
    let group = card.group.as_deref().and_then(Group::from_key)?;

    Some(Rank {
        group,
        since: card.waiting_since.unwrap_or(u64::MAX),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum ListSort {
    /// The order every sidebar shares (`ob_state::order`).
    #[default]
    Wait,
    Name,
    Age,
    /// Lowest first.
    Decor(String),
}

impl ListSort {
    /// The built-in sorts, then each decorator in `ids`, wrapping.
    pub(crate) fn next(&self, ids: &[String]) -> Self {
        let after = |at: usize| ids.get(at).cloned().map_or(Self::Wait, Self::Decor);

        match self {
            Self::Wait => Self::Name,
            Self::Name => Self::Age,
            Self::Age => after(0),
            Self::Decor(id) => ids
                .iter()
                .position(|each| each == id)
                .map_or(Self::Wait, |at| after(at.saturating_add(1))),
        }
    }

    fn label(&self) -> Option<String> {
        match self {
            Self::Wait => None,
            Self::Name => Some("sorted by name".to_owned()),
            Self::Age => Some("sorted by age".to_owned()),
            Self::Decor(id) => Some(format!("sorted by {id}")),
        }
    }
}

const NO_GROUP: &str = "other";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Decorations {
    listed: Vec<SidebarDecorator>,
    rows: BTreeMap<String, RowDecor>,
}

impl Decorations {
    pub(crate) fn of(sidebar: &Sidebar) -> Self {
        Self {
            listed: sidebar.decorators.clone(),
            rows: sidebar
                .workspaces
                .iter()
                .filter_map(|row| Some((row.ws.clone(), row.decor.clone()?)))
                .collect(),
        }
    }

    /// In config order.
    fn offering(&self, gave: impl Fn(&RowDecor, &str) -> bool) -> Vec<String> {
        self.listed
            .iter()
            .filter(|each| self.rows.values().any(|row| gave(row, &each.id)))
            .map(|each| each.id.clone())
            .collect()
    }

    /// `row` is that of `ws` when its card was last placed.
    pub(crate) fn holding(&self, ws: &str, row: Option<RowDecor>) -> Self {
        let mut held = self.clone();

        match row {
            Some(row) => held.rows.insert(ws.to_owned(), row),
            None => held.rows.remove(ws),
        };
        held
    }

    pub(crate) fn row(&self, ws: &str) -> Option<&RowDecor> {
        self.rows.get(ws)
    }

    pub(crate) fn sorts(&self) -> Vec<String> {
        self.offering(|row, id| row.sort.contains_key(id))
    }

    pub(crate) fn groups(&self) -> Vec<String> {
        self.offering(|row, id| row.group.contains_key(id))
    }

    fn sort_value(&self, id: &str, ws: &str) -> Option<f64> {
        self.rows.get(ws)?.sort.get(id).map(|sort| sort.get())
    }

    fn group_of(&self, id: &str, ws: &str) -> String {
        self.rows
            .get(ws)
            .and_then(|row| row.group.get(id))
            .map_or_else(
                || NO_GROUP.to_owned(),
                |name| name.replace(char::is_control, " "),
            )
    }

    /// Each workspace's place among a decorator's values, so a sort can use them as a wait.
    fn places(&self, id: &str) -> BTreeMap<&str, u64> {
        let mut values: Vec<(f64, &str)> = self
            .rows
            .keys()
            .filter_map(|ws| Some((self.sort_value(id, ws)?, ws.as_str())))
            .collect();

        values.sort_by(|one, next| one.0.total_cmp(&next.0));

        let mut place = 0_u64;
        let mut last = None;

        values
            .into_iter()
            .map(|(value, ws)| {
                if last.is_some_and(|last: f64| last.total_cmp(&value).is_ne()) {
                    place = place.saturating_add(1);
                }
                last = Some(value);
                (ws, place)
            })
            .collect()
    }

    /// Groups the config names come first, then the rest by name, then cards with none. The order inside a group stays.
    fn group(&self, id: &str, cards: &mut [Card]) {
        let configured = self
            .listed
            .iter()
            .find(|each| each.id == id)
            .map_or_default(|each| each.groups.as_slice());

        for card in cards.iter_mut() {
            card.block = Some(self.group_of(id, &card.ws));
        }
        cards.sort_by_cached_key(|card| {
            let name = card.block.clone().unwrap_or_default();
            let place = configured
                .iter()
                .position(|each| *each == name)
                .unwrap_or(configured.len());

            (name == NO_GROUP && place == configured.len(), place, name)
        });
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Arrangement {
    pub(crate) sort: ListSort,
    /// None means the state blocks.
    pub(crate) grouping: Option<String>,
}

pub(crate) fn view_caption(
    how: &Arrangement,
    cards: &[Card],
    hidden: Option<usize>,
) -> Option<String> {
    // An unranked card leaves the list in the server's order.
    let sort = if cards.iter().all(|card| rank(card).is_some()) {
        how.sort.clone()
    } else {
        ListSort::Wait
    };
    let grouped = how.grouping.as_ref().map(|id| format!("grouped by {id}"));
    let focus = hidden.map(|count| format!("needs you only, {count} hidden"));
    let parts: Vec<String> = sort
        .label()
        .into_iter()
        .chain(grouped)
        .chain(focus)
        .collect();

    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// A list with a card that has no rank keeps the server's order. The `held` card keeps the state group and times it had, so it
/// stays where it is.
pub(crate) fn arranged(
    list: Vec<Card>,
    held: Option<&Card>,
    how: &Arrangement,
    decor: &Decorations,
) -> Vec<Card> {
    // review environments have no rank, so they stay out of the sort and follow every group
    let (reviews, list): (Vec<Card>, Vec<Card>) = list
        .into_iter()
        .partition(|card| card.block.as_deref() == Some(REVIEWS));

    ranked_first(list, held, how, decor)
        .into_iter()
        .chain(reviews)
        .collect()
}

fn ranked_first(
    mut list: Vec<Card>,
    held: Option<&Card>,
    how: &Arrangement,
    decor: &Decorations,
) -> Vec<Card> {
    if let Some(held) = held
        && let Some(card) = list.iter_mut().find(|card| card.ws == held.ws)
    {
        card.group.clone_from(&held.group);
        card.block.clone_from(&held.block);
        card.waiting_since = held.waiting_since;
        card.since = held.since;
        card.background = held.background;
    }

    let places = match &how.sort {
        ListSort::Decor(id) => decor.places(id),
        ListSort::Wait | ListSort::Name | ListSort::Age => BTreeMap::new(),
    };
    let ranked: Option<Vec<(&str, Rank)>> = list
        .iter()
        .map(|card| {
            let mut found = rank(card)?;

            found.since = match &how.sort {
                ListSort::Wait => found.since,
                ListSort::Name => 0,
                ListSort::Age => card.since.unwrap_or(u64::MAX),
                ListSort::Decor(_) => places.get(card.ws.as_str()).copied().unwrap_or(u64::MAX),
            };
            if how.grouping.is_some() {
                // One state group for all, so only the sort orders the cards inside a decorator's group.
                found.group = Group::Idle;
            }
            Some((card.ws.as_str(), found))
        })
        .collect();
    let Some(ranked) = ranked else {
        // A section gets one head, so its cards must stay together.
        list.sort_by_key(|card| {
            let group = card.group.as_deref().and_then(Group::from_key);
            (group.is_none(), group)
        });
        return list;
    };
    // Numbers order by value, when every name is one `natural` can judge.
    let by_name = if list.iter().all(|card| natural::judgeable(&card.ws)) {
        natural::compare
    } else {
        str::cmp
    };
    let names: Vec<String> = order(&ranked, by_name)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut slots: Vec<Option<Card>> = list.into_iter().map(Some).collect();
    let mut sorted = Vec::with_capacity(slots.len());

    for name in names {
        if let Some(found) = slots
            .iter_mut()
            .find(|slot| slot.as_ref().is_some_and(|card| card.ws == name))
            .and_then(Option::take)
        {
            sorted.push(found);
        }
    }
    if let Some(id) = &how.grouping {
        decor.group(id, &mut sorted);
    }

    sorted
}

/// Titled with the button's text or key.
pub(crate) fn buttons(top: &Top) -> Vec<Command> {
    top.buttons
        .iter()
        .map(|button| Command {
            title: format!("Button: {}", button.text.as_deref().unwrap_or(&button.key)),
            target: Target::Button(button.key.clone()),
        })
        .collect()
}

fn state_look(row: &SidebarRow, groups: &[GroupLook]) -> StateLook {
    let found = |key: &str| groups.iter().find(|group| group.key == key);
    let ink = |look: Option<&GroupLook>| {
        look.and_then(|look| look.color.as_deref())
            .map(|name| color_token(Some(name)))
    };
    let own = row.group.as_deref().and_then(found);

    StateLook {
        label: own
            .and_then(|look| look.label.as_deref())
            .map(|label| label.replace(char::is_control, " ")),
        ink: ink(own),
        stuck: ink(found(Group::Stuck.key())),
        idle: ink(found(Group::Idle.key())),
        done: ink(found(Group::Done.key())),
    }
}

fn card(
    row: &SidebarRow,
    prs: Option<&Prs>,
    groups: &[GroupLook],
    titles: &BTreeMap<&str, &str>,
) -> Card {
    Card {
        ws: row.ws.clone(),
        activity: Activity::from_name(row.agent.state.as_str()),
        claims: row.repos.iter().map(|claim| claim_of(claim, prs)).collect(),
        iceboxed: row.iceboxed,
        blocked: row.blocked,
        review: row.review,
        group: row.group.clone(),
        waiting_since: row.waiting_since,
        face: Face {
            state_look: state_look(row, groups),
            ..face(row, titles)
        },
        block: if row.review {
            Some(REVIEWS.to_owned())
        } else {
            block_of(row.group.as_deref())
        },
        since: row.agent.since,
        background: row
            .group
            .as_deref()
            .and_then(Group::from_key)
            .is_some_and(|group| group.block() == Block::Active),
        tasks: row
            .tasks
            .as_ref()
            .map(ob_task::counts_text)
            .filter(|text| !text.is_empty()),
    }
}

fn logged_out(row: &SidebarRow) -> bool {
    row.agent.state.as_str() == "login"
}

fn face(row: &SidebarRow, titles: &BTreeMap<&str, &str>) -> Face {
    let state = row.state.as_ref();

    Face {
        state_look: StateLook::default(),
        remove_error: row.remove_error.clone(),
        title: row.title.clone(),
        item: row.item.clone(),
        item_url: row.item_url.clone(),
        priority: row.priority.as_ref().map(|found| Priority {
            name: found.name.clone(),
            icon: found.icon.clone(),
        }),
        context: row.context.map(|found| ContextUse {
            pct: found.pct,
            compacted: found.compacted,
        }),
        detail: state.map(|card| card.headline.text.clone()),
        ask: state.and_then(|card| {
            card.pending
                .iter()
                .filter_map(|item| item.detail.as_ref().map(|detail| (item.since, detail)))
                .min_by_key(|(since, _)| *since)
                .map(|(_, detail)| detail.clone())
        }),
        progress: state
            .and_then(|card| card.progress.as_ref())
            .map(|found| Progress {
                cells: found.cells.clone(),
                current: found.current.clone(),
                mergeable: found.mergeable,
                closed: found.closed,
            }),
        steps: state
            .and_then(|card| card.progress.as_ref()?.steps.as_ref())
            .map(step_list),
        errors: row.turn.as_ref().and_then(|turn| turn.errors).unwrap_or(0),
        turn: row.turn.as_ref().map(|turn| LastTurn {
            ms: turn
                .ended_at
                .zip(turn.started_at)
                .map(|(end, start)| end.saturating_sub(start)),
            edits: turn.edits.unwrap_or(0),
        }),
        inbox: row.inbox_unread.unwrap_or(0),
        logged_out: logged_out(row),
        task_tally: task_tally(row),
        tallies: tallies(row),
        hold: row.hold.as_ref().map(|hold| {
            let blocker = hold.workspace.as_deref();

            crate::hold::words(hold, blocker.and_then(|ws| titles.get(ws).copied()))
        }),
        idle_days: row.idle_days,
    }
}

fn tallies(row: &SidebarRow) -> Tallies {
    let counts = row.tasks.unwrap_or_default();
    let feedback = row.feedback.unwrap_or_default();

    Tallies {
        feedback_open: feedback.open,
        feedback_settled: feedback.settled,
        inbox_stuck: row.inbox_stuck.unwrap_or(0),
        left: counts.left,
        blocked: counts.blocked,
        acs_open: counts.acs_open,
        acs_settled: counts.acs_met.saturating_add(counts.acs_skipped),
    }
}

fn task_tally(row: &SidebarRow) -> Option<TaskTally> {
    let (counts, done) = row.tasks.zip(row.tasks_done)?;
    let total = done
        .saturating_add(counts.left)
        .saturating_add(counts.blocked);

    (total > 0).then_some(TaskTally { done, total })
}

fn claim_of(claim: &RepoClaim, prs: Option<&Prs>) -> Claim {
    let listed = claim.pr.and_then(|number| {
        prs?.rows
            .iter()
            .find(|row| row.repo == claim.repo && row.number == number)
    });
    let ci = claim
        .ci
        .as_deref()
        .or_else(|| listed.and_then(|row| row.ci.as_deref()))
        .and_then(Ci::from_name);
    Claim {
        repo: claim.repo.clone(),
        branch: claim.branch.clone(),
        pr: claim.pr,
        stack: claim.stack.clone(),
        ci,
        failing: claim.failing.clone(),
        jobs: claim.jobs.map(|jobs| ClaimJobs {
            done: jobs.done,
            total: jobs.total,
            running: jobs.running,
            cut: jobs.cut,
        }),
        job_list: claim.job_list.iter().filter_map(header_job).collect(),
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Listing;
    use ob_gui_api::{
        Activity, Ci, ContextUse, Face, HoldFace, HoldKind, HoldWait, LastTurn, Priority, Progress,
        StateLook, Tallies, TaskTally,
    };
    use ob_gui_api::{Command, Target};
    use ob_proto::gui::{Prs, Sidebar, Top};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use ob_state::Group;

    use super::{
        Arrangement, Badge, Decorations, ListSort, arranged, badges, block_name, block_of, buttons,
        cards, needs_you, rail, view_caption,
    };

    #[test]
    fn only_the_work_of_a_workspace_that_needs_you_is_listed() -> Result<(), serde_json::Error> {
        let row = |ws: &str, group: &str, item: &str| {
            json!({"ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                "blocked": false, "group": group, "item": item})
        };
        let sidebar: Sidebar = serde_json::from_value(json!({"workspaces": [
            row("a", "waiting-for-input", "#1"),
            row("b", "done", "#2"),
        ]}))?;

        assert_eq!(needs_you(&sidebar).into_iter().collect::<Vec<_>>(), ["#1"]);
        Ok(())
    }

    #[test]
    fn the_rail_has_a_numbered_plate_per_card_that_needs_you_and_badges_for_the_rest() {
        let card = |ws: &str, group: &str, iceboxed: bool| ob_gui_api::Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed,
            blocked: false,
            review: false,
            group: Some(group.to_owned()),
            waiting_since: None,
            face: Face::default(),
            block: block_of(Some(group)),
            tasks: None,
            since: None,
            background: false,
        };
        let mut cards = [
            card("a", "waiting-for-input", false),
            card("b", "iceboxed", true),
            card("c", "ci-failing", false),
            card("d", "idle", false),
            card("e", "idle", false),
        ];

        // As under a decorator's grouping.
        for card in &mut cards {
            card.block = Some("infra".to_owned());
        }

        let shown = rail(&cards, &[], Listing::Own);

        let plates: Vec<_> = shown
            .plates
            .iter()
            .map(|(card, number)| (card.ws.as_str(), *number))
            .collect();
        assert_eq!(plates, [("a", Some(1)), ("c", Some(2))]);
        let rest: Vec<_> = shown
            .rest
            .iter()
            .flat_map(|(_, badges)| badges)
            .map(|badge| (badge.group.key(), badge.names.clone()))
            .collect();
        assert_eq!(
            rest,
            [
                ("idle", vec!["d".to_owned(), "e".to_owned()]),
                ("iceboxed", vec!["b".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_rail_plate_past_nine_takes_no_number() {
        let cards: Vec<_> = (1..=10)
            .map(|index| ob_gui_api::Card {
                ws: format!("w{index}"),
                activity: Activity::Idle,
                claims: Vec::new(),
                iceboxed: false,
                blocked: false,
                review: false,
                group: Some("waiting-for-input".to_owned()),
                waiting_since: None,
                face: Face::default(),
                block: block_of(Some("waiting-for-input")),
                tasks: None,
                since: None,
                background: false,
            })
            .collect();

        let numbers: Vec<_> = rail(&cards, &[], Listing::Own)
            .plates
            .iter()
            .map(|(_, number)| *number)
            .collect();

        assert_eq!(numbers[8..], [Some(9), None]);
    }

    #[test]
    fn a_logged_out_workspace_keeps_its_rail_plate() {
        let card = |ws: &str, logged_out: bool| ob_gui_api::Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
            group: Some("paused".to_owned()),
            waiting_since: None,
            face: Face {
                logged_out,
                ..Face::default()
            },
            block: block_of(Some("paused")),
            tasks: None,
            since: None,
            background: false,
        };
        let cards = [card("asleep", false), card("expired", true)];

        let shown = rail(&cards, &[], Listing::Own);
        let plates: Vec<_> = shown
            .plates
            .iter()
            .map(|(card, _)| card.ws.as_str())
            .collect();

        assert_eq!(plates, ["expired"]);
    }

    #[test]
    fn the_rail_lists_one_kind_and_each_card_keeps_its_number() {
        let card = |ws: &str, review| ob_gui_api::Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review,
            group: None,
            waiting_since: None,
            face: Face::default(),
            block: None,
            tasks: None,
            since: None,
            background: false,
        };
        let cards = [card("a", false), card("r", true), card("b", false)];

        let shown = |listing| -> Vec<_> {
            rail(&cards, &[], listing)
                .plates
                .iter()
                .map(|(card, number)| (card.ws.as_str(), *number))
                .collect()
        };

        assert_eq!(shown(Listing::Own), [("a", Some(1)), ("b", Some(3))]);
        assert_eq!(shown(Listing::Reviews), [("r", Some(2))]);
    }

    const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
    const TOP: &str = include_str!("../../../proto/fixtures/gui/gui-top.full.json");
    const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");

    #[test]
    fn the_fixture_sidebar_becomes_cards() -> Result<(), serde_json::Error> {
        let sidebar: Sidebar = serde_json::from_str(SIDEBAR)?;
        let list = cards(&sidebar, None);
        let shape: Vec<_> = list
            .iter()
            .map(|card| {
                (
                    card.ws.as_str(),
                    card.activity,
                    card.claims.len(),
                    card.iceboxed,
                    card.blocked,
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("ws1", Activity::Busy, 2, false, false),
                ("ws2", Activity::Waiting, 0, true, true)
            ]
        );
        let tasks: Vec<_> = list.iter().map(|card| card.tasks.as_deref()).collect();
        assert_eq!(tasks, [Some("1 left · AC 0/1"), None]);
        let first = list.first().and_then(|card| card.claims.first());
        assert_eq!(first.map(|claim| claim.pr), Some(Some(7)));
        assert_eq!(first.map(|claim| claim.ci), Some(Some(Ci::Failing)));
        Ok(())
    }

    #[test]
    fn a_card_carries_what_the_row_says_of_its_work() -> Result<(), serde_json::Error> {
        let sidebar: Sidebar = serde_json::from_str(SIDEBAR)?;
        let face = cards(&sidebar, None)
            .into_iter()
            .find(|card| card.ws == "ws1")
            .map(|card| card.face);

        assert_eq!(
            face,
            Some(Face {
                title: Some("add x".to_owned()),
                item: Some("#1".to_owned()),
                item_url: Some("https://github.com/acme/app/issues/1".to_owned()),
                detail: Some("working".to_owned()),
                priority: Some(Priority {
                    name: "normal".to_owned(),
                    icon: "P".to_owned(),
                }),
                context: Some(ContextUse {
                    pct: 62,
                    compacted: false,
                }),
                turn: Some(LastTurn {
                    ms: Some(3_000),
                    edits: 3,
                }),
                inbox: 2,
                task_tally: Some(TaskTally { done: 1, total: 2 }),
                tallies: Tallies {
                    left: 1,
                    acs_open: 1,
                    ..Tallies::default()
                },
                hold: Some(HoldFace {
                    kind: HoldKind::Asleep,
                    label: "stopped, machine pressure".to_owned(),
                    why: "Its processes are stopped to relieve the machine.",
                    waits: vec![HoldWait {
                        text: "CPU 96%, to drop under 72%".to_owned(),
                        url: None,
                        ws: None,
                        checks: false,
                    }],
                    thaws: "Resumes when the machine is calm.",
                    since: Some(1_759_999_990_000),
                    thaw: false,
                }),
                ..Face::default()
            })
        );
        Ok(())
    }

    #[test]
    fn a_card_carries_the_errors_of_its_last_turn() -> Result<(), serde_json::Error> {
        let mut raw: serde_json::Value = serde_json::from_str(SIDEBAR)?;
        raw["workspaces"][0]["turn"]["errors"] = json!(3);
        let sidebar: Sidebar = serde_json::from_value(raw)?;
        let errors: Vec<u64> = cards(&sidebar, None)
            .iter()
            .map(|card| card.face.errors)
            .collect();

        assert_eq!(errors, [3, 0]);
        Ok(())
    }

    #[test]
    fn a_card_asks_the_longest_waiting_question_that_has_words() -> Result<(), serde_json::Error> {
        let pending = |since: u64, detail: Option<&str>| json!({"kind": "question", "count": 1, "since": since, "detail": detail});
        for (pending, want) in [
            (vec![], None),
            (vec![pending(1, None)], None),
            (vec![pending(2, Some("only"))], Some("only")),
            (
                vec![
                    pending(1, None),
                    pending(9, Some("new")),
                    pending(3, Some("old")),
                ],
                Some("old"),
            ),
        ] {
            let sidebar: Sidebar = serde_json::from_value(json!({"workspaces": [{
                "ws": "w",
                "agent": {"state": "waiting"},
                "repos": [],
                "iceboxed": false,
                "blocked": false,
                "state": {
                    "headline": {"key": "pending.question", "class": "pending", "glyph": "", "color": "", "text": "asks"},
                    "chips": [],
                    "pending": pending,
                    "progress": {"cells": ["done", "pending"], "current": "check", "mergeable": false, "closed": false, "text": "check", "bar": []},
                },
            }]}))?;
            let face = cards(&sidebar, None)
                .into_iter()
                .map(|card| card.face)
                .next();

            assert_eq!(
                face.as_ref().and_then(|face| face.detail.as_deref()),
                Some("asks")
            );
            assert_eq!(
                face.as_ref().and_then(|face| face.progress.clone()),
                Some(Progress {
                    cells: vec!["done".to_owned(), "pending".to_owned()],
                    current: "check".to_owned(),
                    mergeable: false,
                    closed: false,
                })
            );
            assert_eq!(face.and_then(|face| face.ask).as_deref(), want);
        }
        Ok(())
    }

    fn grouped(ws: &str, group: &str, since: Option<u64>) -> ob_gui_api::Card {
        ob_gui_api::Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
            group: Some(group.to_owned()),
            waiting_since: since,
            face: Face::default(),
            block: block_of(Some(group)),
            tasks: None,
            since: None,
            background: false,
        }
    }

    fn names(list: &[ob_gui_api::Card]) -> Vec<&str> {
        list.iter().map(|card| card.ws.as_str()).collect()
    }

    #[test]
    fn grouped_cards_list_by_group_then_wait_then_name_in_their_blocks() {
        let list = arranged(
            vec![
                grouped("idle", "idle", None),
                grouped("work-b", "burning-tokens", Some(5)),
                grouped("ask-new", "waiting-for-input", Some(900)),
                grouped("props", "comment-proposals", Some(800)),
                grouped("ask-old", "waiting-for-input", Some(100)),
                grouped("work-a", "burning-tokens", Some(5)),
                grouped("cold", "iceboxed", None),
            ],
            None,
            &Arrangement::default(),
            &Decorations::default(),
        );
        let blocks: Vec<String> = list
            .iter()
            .filter_map(|card| card.block.as_deref().map(block_name))
            .collect();

        assert_eq!(
            names(&list),
            [
                "props", "ask-old", "ask-new", "work-a", "work-b", "idle", "cold"
            ]
        );
        assert_eq!(
            blocks,
            [
                "Comment proposals",
                "Needs input",
                "Needs input",
                "Working",
                "Working",
                "Idle",
                "Iceboxed"
            ]
        );
    }

    #[test]
    fn each_sort_orders_inside_the_group_and_keeps_the_groups() {
        let card = |ws, group, waited, since| ob_gui_api::Card {
            since: Some(since),
            ..grouped(ws, group, Some(waited))
        };
        let list = vec![
            card("b", "waiting-for-input", 1, 30),
            card("c", "waiting-for-input", 2, 10),
            card("a", "waiting-for-input", 3, 20),
            card("z", "comment-proposals", 9, 90),
        ];

        for (sort, expect) in [
            (ListSort::Wait, ["z", "b", "c", "a"]),
            (ListSort::Name, ["z", "a", "b", "c"]),
            (ListSort::Age, ["z", "c", "a", "b"]),
        ] {
            let how = Arrangement {
                sort: sort.clone(),
                grouping: None,
            };
            let sorted = arranged(list.clone(), None, &how, &Decorations::default());

            assert_eq!(names(&sorted), expect, "{sort:?}");
        }
    }

    #[test]
    fn the_caption_names_only_what_differs_from_the_default_view() {
        for (sort, hidden, expect) in [
            (ListSort::Wait, None, None),
            (ListSort::Name, None, Some("sorted by name")),
            (ListSort::Wait, Some(2), Some("needs you only, 2 hidden")),
            (
                ListSort::Age,
                Some(0),
                Some("sorted by age · needs you only, 0 hidden"),
            ),
        ] {
            let how = Arrangement {
                sort,
                grouping: None,
            };

            assert_eq!(view_caption(&how, &[], hidden).as_deref(), expect);
        }
    }

    fn decorated() -> Result<Decorations, serde_json::Error> {
        let row = |ws: &str, decor: serde_json::Value| {
            json!({"ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                "blocked": false, "decor": decor})
        };
        let sidebar: Sidebar = serde_json::from_value(json!({
            "decorators": [{"id": "area", "groups": ["web", "core"]}, {"id": "rank"}],
            "workspaces": [
                row("a", json!({"group": {"area": "core"}, "sort": {"rank": 2.5}})),
                row("b", json!({"group": {"area": "docs"}, "sort": {"rank": -1}})),
                row("c", json!({"group": {"area": "web"}})),
                row("d", json!(null)),
                row("e", json!({"group": {"area": "core"}, "sort": {"rank": 1}})),
            ],
        }))?;

        Ok(Decorations::of(&sidebar))
    }

    fn cards_of(names: &[&str]) -> Vec<ob_gui_api::Card> {
        names.iter().map(|ws| grouped(ws, "idle", None)).collect()
    }

    #[test]
    fn a_decorator_offers_what_it_gave_and_sorts_by_its_values() -> Result<(), serde_json::Error> {
        let decor = decorated()?;
        let how = Arrangement {
            sort: ListSort::Decor("rank".to_owned()),
            grouping: None,
        };
        let sorted = arranged(cards_of(&["a", "b", "c", "d", "e"]), None, &how, &decor);

        assert_eq!(decor.sorts(), ["rank"]);
        assert_eq!(decor.groups(), ["area"]);
        assert_eq!(names(&sorted), ["b", "e", "a", "c", "d"]);
        Ok(())
    }

    #[test]
    fn a_group_view_lists_configured_groups_then_the_rest_then_other()
    -> Result<(), serde_json::Error> {
        let how = Arrangement {
            sort: ListSort::Name,
            grouping: Some("area".to_owned()),
        };
        let list = arranged(
            cards_of(&["e", "d", "c", "b", "a"]),
            None,
            &how,
            &decorated()?,
        );
        let heads: Vec<&str> = list
            .iter()
            .filter_map(|card| card.block.as_deref())
            .collect();

        assert_eq!(names(&list), ["c", "a", "e", "b", "d"]);
        assert_eq!(heads, ["web", "core", "core", "docs", "other"]);

        let mut named = decorated()?;
        for each in &mut named.listed {
            each.groups = vec!["other".to_owned(), "web".to_owned()];
        }
        let list = arranged(cards_of(&["c", "d"]), None, &how, &named);
        assert_eq!(names(&list), ["d", "c"]);
        Ok(())
    }

    #[test]
    fn the_sort_key_walks_the_built_in_sorts_then_each_decorator() {
        let ids = ["rank".to_owned()];
        let mut sort = ListSort::Wait;

        for expect in [
            ListSort::Name,
            ListSort::Age,
            ListSort::Decor("rank".to_owned()),
            ListSort::Wait,
        ] {
            sort = sort.next(&ids);
            assert_eq!(sort, expect);
        }

        let unranked = [grouped("a", "no-such-group", None)];
        let how = Arrangement {
            sort: ListSort::Name,
            grouping: None,
        };
        assert_eq!(view_caption(&how, &unranked, None), None);
    }

    #[test]
    fn names_with_numbers_order_by_their_value() {
        let list = vec![
            grouped("gh-x-2177", "idle", None),
            grouped("gh-x-999", "idle", None),
        ];
        let how = Arrangement {
            sort: ListSort::Name,
            grouping: None,
        };
        let sorted = arranged(list, None, &how, &Decorations::default());

        assert_eq!(names(&sorted), ["gh-x-999", "gh-x-2177"]);
    }

    #[test]
    fn a_section_has_one_badge_for_its_state_in_list_order() {
        let list = [
            grouped("w1", "waiting-on-others", None),
            grouped("ask", "waiting-for-input", None),
            grouped("b1", "burning-tokens", None),
            grouped("w2", "waiting-on-others", None),
        ];
        let badge = |group, names: &[&str]| Badge {
            group,
            look: StateLook::default(),
            names: names.iter().map(|&name| name.to_owned()).collect(),
        };

        assert_eq!(
            badges(&list, "Waiting on others"),
            [badge(Group::WaitingOnOthers, &["w1", "w2"])]
        );
    }

    #[test]
    fn a_held_card_keeps_the_group_it_had() {
        let held = grouped("b", "burning-tokens", Some(2));
        let list = arranged(
            vec![
                grouped("a", "burning-tokens", Some(1)),
                grouped("b", "comment-proposals", Some(9)),
                grouped("c", "burning-tokens", Some(3)),
            ],
            Some(&held),
            &Arrangement::default(),
            &Decorations::default(),
        );

        assert_eq!(names(&list), ["a", "b", "c"]);
        assert_eq!(
            list.iter()
                .filter(|card| card.group.as_deref() == Some("burning-tokens"))
                .count(),
            3
        );
    }

    #[test]
    fn review_environments_follow_every_group_without_stopping_the_sort() {
        let mut review = grouped("a-review", "idle", None);

        review.group = None;
        review.block = Some(ob_state::REVIEWS.to_owned());

        let list = arranged(
            vec![
                review,
                grouped("idle", "idle", None),
                grouped("ask", "waiting-for-input", Some(1)),
            ],
            None,
            &Arrangement::default(),
            &Decorations::default(),
        );

        assert_eq!(names(&list), ["ask", "idle", "a-review"]);
    }

    #[test]
    fn a_list_with_an_unranked_card_keeps_the_servers_order() {
        let mut plain = grouped("a", "idle", None);
        plain.group = None;
        let list = arranged(
            vec![grouped("z", "burning-tokens", Some(1)), plain],
            None,
            &Arrangement::default(),
            &Decorations::default(),
        );

        assert_eq!(
            list.iter().map(|card| card.ws.as_str()).collect::<Vec<_>>(),
            ["z", "a"]
        );
    }

    #[test]
    fn a_group_this_build_does_not_know_never_splits_a_block() {
        let list = arranged(
            vec![
                grouped("a", "burning-tokens", Some(1)),
                grouped("new", "a-later-group", None),
                grouped("b", "burning-tokens", Some(2)),
                grouped("c", "waiting-for-input", Some(3)),
            ],
            None,
            &Arrangement::default(),
            &Decorations::default(),
        );

        assert_eq!(names(&list), ["c", "a", "b", "new"]);
    }

    #[test]
    fn a_claimed_pr_takes_its_check_result_from_the_pr_list() -> Result<(), serde_json::Error> {
        let sidebar: Sidebar = serde_json::from_str(SIDEBAR)?;
        let mut prs: Prs = serde_json::from_str(PRS)?;
        for row in prs.rows.iter_mut().filter(|row| row.number == 7) {
            row.ci = Some("failure".to_owned());
        }
        let ci: Vec<_> = cards(&sidebar, Some(&prs))
            .iter()
            .flat_map(|card| {
                card.claims
                    .iter()
                    .map(|claim| (claim.repo.clone(), claim.ci))
            })
            .collect();
        assert_eq!(
            ci,
            [
                ("app".to_owned(), Some(Ci::Failing)),
                ("lib".to_owned(), None)
            ]
        );
        Ok(())
    }

    #[test]
    fn each_top_button_becomes_a_palette_command() -> Result<(), serde_json::Error> {
        let top: Top = serde_json::from_str(TOP)?;
        assert_eq!(
            buttons(&top),
            [Command {
                title: "Button: open".to_owned(),
                target: Target::Button("app/open".to_owned()),
            }]
        );
        Ok(())
    }
}
