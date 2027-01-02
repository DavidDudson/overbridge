//! What needs you, in the order the key and the top-bar panel take it: agents, then your pull requests to merge, then
//! reviews asked of you.

use std::collections::HashSet;

use gpui::Task;
use ob_gui_api::Card;
use ob_proto::gui::PrRow;
use ob_state::{Group, Rank};

use crate::controls::button;
use crate::lucide::Lucide;

/// Half periods of one flash, which is two blinks.
const FLASH_PHASES: u8 = 4;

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
    /// What makes it new to the bell. A PR's link moves to its workspace once one claims it, so its name decides.
    const fn arrival(&self) -> (Section, Result<&Spot, &str>) {
        let name = match self.section {
            Section::Agents => Ok(&self.target),
            Section::Mergeable | Section::Reviews => Err(self.title.as_str()),
        };

        (self.section, name)
    }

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
    pub(crate) bell: Bell,
    /// Held only for the flash; dropping it stops the timer.
    pub(crate) timer: Option<Task<()>>,
}

/// What the bell last saw, and how much of its flash is left.
#[derive(Debug, Default)]
pub(crate) struct Bell {
    seen: Vec<Needed>,
    left: u8,
}

impl Bell {
    /// Takes the list as it is now; true when an item arrived, which starts a flash.
    pub(crate) fn read(&mut self, items: &[Needed]) -> bool {
        let arrived = items.iter().any(|item| {
            !self
                .seen
                .iter()
                .any(|seen| seen.arrival() == item.arrival())
        });
        if self.seen != items {
            self.seen = items.to_vec();
        }
        if arrived {
            self.left = FLASH_PHASES;
        } else if items.is_empty() {
            self.left = 0;
        }

        arrived
    }

    /// Half a period on; false when the flash is over.
    pub(crate) const fn tick(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.left > 0
    }

    pub(crate) const fn look(&self) -> button::Bell {
        match (self.seen.is_empty(), self.left) {
            (true, _) => button::Bell::Quiet,
            (false, left) if left > 0 && left % 2 == 0 => button::Bell::Flash,
            (false, _) => button::Bell::Lit,
        }
    }
}

/// What the list is made of.
pub(crate) struct Sources<'a> {
    pub(crate) cards: &'a [Card],
    /// The orchestrator's pending question.
    pub(crate) question: Option<&'a str>,
    pub(crate) ready: Vec<&'a PrRow>,
    pub(crate) gated: Vec<&'a PrRow>,
    pub(crate) reviews: Vec<&'a PrRow>,
}

fn short(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

/// A claim names a repo as it is registered and a row by `owner/name`, so the branch decides where both name one.
fn claims(card: &Card, pr: &PrRow) -> bool {
    card.claims.iter().any(|claim| {
        claim.pr == Some(pr.number)
            && match (&claim.branch, &pr.branch) {
                (Some(claimed), Some(branch)) => claimed == branch,
                _ => short(&claim.repo) == short(&pr.repo),
            }
    })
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
        | Group::WaitingOnCi
        | Group::WaitingOnOthers
        | Group::Idle
        | Group::Done
        | Group::Paused
        | Group::LocalReview
        | Group::Iceboxed => Lucide::TriangleAlert,
    }
}

fn of_card(card: &Card, section: Section, icon: Lucide, detail: Option<&String>) -> Needed {
    Needed {
        section,
        target: Spot::Workspace(card.ws.clone()),
        icon,
        title: card.face.item.clone().unwrap_or_else(|| {
            card.face
                .title
                .as_ref()
                .map_or_else(|| card.ws.clone(), |title| format!("{title} ({})", card.ws))
        }),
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
            let group = group_of(card).filter(|group| {
                group.waits_on_user(card.face.logged_out) && *group != Group::Stuck
            })?;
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
        .filter(|card| !sources.gated.iter().any(|pr| claims(card, pr)))
        .collect();
    let shown: HashSet<&str> = listed.iter().map(|card| card.ws.as_str()).collect();
    let rows = sources.ready.iter().filter_map(|pr| {
        let holder = sources.cards.iter().find(|card| claims(card, pr));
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

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Claim, Face, Progress};
    use pretty_assertions::assert_eq;

    use super::*;

    fn card(ws: &str, group: &str, since: u64) -> Card {
        Card {
            ws: ws.to_owned(),
            activity: Activity::from_name("idle"),
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
            group: Some(group.to_owned()),
            waiting_since: Some(since),
            face: Face::default(),
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    /// A card whose PR may merge, its repo registered under another name than the PR list gives.
    fn merging(ws: &str, number: u64) -> Card {
        let mut card = card(ws, "review-ready", 1);
        card.claims = vec![Claim {
            repo: "web".to_owned(),
            branch: Some(format!("feat/{number}")),
            pr: Some(number),
            ci: None,
            failing: Vec::new(),
            jobs: None,
            stack: Vec::new(),
            job_list: Vec::new(),
        }];
        card.face.progress = Some(Progress {
            cells: Vec::new(),
            current: String::new(),
            mergeable: true,
            closed: false,
        });
        card
    }

    fn row(number: u64) -> PrRow {
        serde_json::from_value(serde_json::json!({
            "repo": "acme/frontend", "number": number, "title": "t", "url": format!("u{number}"),
            "author": "me", "draft": false, "updatedAt": "", "branch": format!("feat/{number}")
        }))
        .expect("a row")
    }

    fn listed(items: &[Needed]) -> Vec<(Section, Spot)> {
        items
            .iter()
            .map(|item| (item.section, item.target.clone()))
            .collect()
    }

    fn workspace(ws: &str) -> Spot {
        Spot::Workspace(ws.to_owned())
    }

    #[test]
    fn agents_come_first_in_group_order_then_merges_then_reviews() {
        let cards = [
            merging("ship", 7),
            card("red", "ci-failing", 1),
            card("jammed", "stuck", 1),
            card("asks", "waiting-for-input", 5),
            card("busy", "idle", 1),
        ];
        let (ready, asked) = (row(7), row(8));

        let items = needed(&Sources {
            cards: &cards,
            question: Some("go?"),
            ready: vec![&ready],
            gated: Vec::new(),
            reviews: vec![&asked],
        });

        assert_eq!(
            listed(&items),
            [
                (Section::Agents, Spot::Orchestrator),
                (Section::Agents, workspace("asks")),
                (Section::Agents, workspace("red")),
                (Section::Mergeable, workspace("ship")),
                (Section::Reviews, Spot::Url("u8".to_owned())),
            ]
        );
    }

    #[test]
    fn a_logged_out_workspace_is_needed_though_paused() {
        let mut logged_out = card("logged-out", "paused", 1);
        logged_out.face.logged_out = true;
        let cards = [logged_out, card("waiting", "paused", 1)];

        let items = needed(&Sources {
            cards: &cards,
            question: None,
            ready: Vec::new(),
            gated: Vec::new(),
            reviews: Vec::new(),
        });

        assert_eq!(
            listed(&items),
            vec![(Section::Agents, workspace("logged-out"))]
        );
    }

    #[test]
    fn a_gated_pr_is_not_one_to_merge() {
        let cards = [merging("ship", 7)];
        let gated = row(7);

        let items = needed(&Sources {
            cards: &cards,
            question: None,
            ready: Vec::new(),
            gated: vec![&gated],
            reviews: Vec::new(),
        });

        assert_eq!(listed(&items), []);
    }

    #[test]
    fn a_repeated_key_press_steps_on_and_wraps() {
        let cards = [
            card("a", "waiting-for-input", 1),
            card("b", "waiting-for-input", 2),
        ];
        let items = needed(&Sources {
            cards: &cards,
            question: None,
            ready: Vec::new(),
            gated: Vec::new(),
            reviews: Vec::new(),
        });

        let first = after(&items, None);
        let second = after(&items, first);
        let third = after(&items, second);

        let opened = [first, second, third].map(|item| item.map(|item| item.target.clone()));
        assert_eq!(opened, ["a", "b", "a"].map(|ws| Some(workspace(ws))));
    }

    fn waiting(names: &[&str]) -> Vec<Needed> {
        let cards: Vec<Card> = names
            .iter()
            .map(|ws| card(ws, "waiting-for-input", 1))
            .collect();

        needed(&Sources {
            cards: &cards,
            question: None,
            ready: Vec::new(),
            gated: Vec::new(),
            reviews: Vec::new(),
        })
    }

    #[test]
    fn the_bell_flashes_twice_for_an_arrival_and_rests_lit() {
        use button::Bell::{Flash, Lit};
        let mut bell = Bell::default();

        assert!(bell.read(&waiting(&["a"])));
        let mut looks = vec![bell.look()];
        while bell.tick() {
            looks.push(bell.look());
        }
        looks.push(bell.look());

        assert_eq!(looks, [Flash, Lit, Flash, Lit, Lit]);
    }

    #[test]
    fn a_review_that_gains_its_workspace_is_not_an_arrival() {
        let asked = row(8);
        let listed = needed(&Sources {
            cards: &[],
            question: None,
            ready: Vec::new(),
            gated: Vec::new(),
            reviews: vec![&asked],
        });
        let opened: Vec<Needed> = listed
            .iter()
            .map(|item| Needed {
                target: workspace("review-8"),
                ..item.clone()
            })
            .collect();
        let mut bell = Bell::default();
        bell.read(&listed);

        assert!(!bell.read(&opened));
    }

    #[test]
    fn the_bell_flashes_only_for_an_item_it_has_not_seen() {
        use button::Bell::{Flash, Lit, Quiet};
        // (the list before, the list now, flashes, look)
        let cases: [(&[&str], &[&str], bool, button::Bell); 4] = [
            (&["a"], &["a"], false, Lit),
            (&["a", "b"], &["b"], false, Lit),
            (&["a"], &["b"], true, Flash),
            (&["a"], &[], false, Quiet),
        ];

        for (before, now, flashes, look) in cases {
            let mut bell = Bell::default();
            bell.read(&waiting(before));
            while bell.tick() {}

            let got = (bell.read(&waiting(now)), bell.look());

            assert_eq!(got, (flashes, look), "{before:?} then {now:?}");
        }
    }
}
