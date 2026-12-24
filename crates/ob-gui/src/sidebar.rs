//! The sidebar the window shows: ob-proto's `gui` models, read from the server, turned into the cards of `ob-gui-api`.

use ob_gui_api::{
    Activity, Card, Ci, Claim, Command, ContextUse, Face, LimitWindow, Priority, Progress,
    ServerFacts, Target,
};
use ob_proto::gui::{Prs, RepoClaim, Sidebar, SidebarRow, Top};
use std::collections::BTreeMap;

use ob_state::{Block, Group, Rank, order};

/// The sidebar's cards in the server's order; `arranged` puts them in list order.
pub(crate) fn cards(sidebar: &Sidebar, prs: Option<&Prs>) -> Vec<Card> {
    sidebar
        .workspaces
        .iter()
        .map(|row| card(row, prs))
        .collect()
}

/// The server's version and the usage limits it read.
pub(crate) fn server_facts(sidebar: &Sidebar) -> ServerFacts {
    let window = |read: ob_proto::gui::LimitWindow| LimitWindow {
        pct: read.pct,
        resets_at: read.resets_at,
    };

    ServerFacts {
        version: sidebar.server_version.clone(),
        five_hour: sidebar
            .limits
            .and_then(|limits| limits.five_hour)
            .map(window),
        weekly: sidebar.limits.and_then(|limits| limits.weekly).map(window),
    }
}

/// The key of the block the group named `group` is in; none for no group or one this build does not know.
fn block_of(group: Option<&str>) -> Option<String> {
    group
        .and_then(Group::from_key)
        .map(|found| found.block().label().to_owned())
}

/// The key of the one block the list starts with open.
pub(crate) const fn first_open() -> &'static str {
    Block::NeedsYou.label()
}

/// A block's head text: its key with a capital.
pub(crate) fn block_name(block: &str) -> String {
    let mut letters = block.chars();

    letters
        .next()
        .map_or_default(|first| first.to_uppercase().chain(letters).collect())
}

/// The workspaces of one state inside a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Badge {
    pub(crate) group: Group,
    pub(crate) names: Vec<String>,
}

/// One badge per state among the cards of `block`, in list order.
pub(crate) fn badges(cards: &[Card], block: &str) -> Vec<Badge> {
    let mut states: BTreeMap<Group, Vec<String>> = BTreeMap::new();

    for card in cards {
        let inside = card.block.as_deref() == Some(block);

        if let Some(group) = card
            .group
            .as_deref()
            .filter(|_| inside)
            .and_then(Group::from_key)
        {
            states.entry(group).or_default().push(card.ws.clone());
        }
    }

    states
        .into_iter()
        .map(|(group, names)| Badge { group, names })
        .collect()
}

/// What the collapsed sidebar shows.
pub(crate) struct Rail<'a> {
    /// A plate per card that needs the user, or has no block, with the number Alt opens it by; frozen cards take none.
    pub(crate) plates: Vec<(&'a Card, Option<usize>)>,
    /// The badges of each other block, in list order.
    pub(crate) rest: Vec<(&'a str, Vec<Badge>)>,
}

pub(crate) fn rail(cards: &[Card]) -> Rail<'_> {
    let mut number = 0_usize;
    let mut plates = Vec::new();
    let mut rest: Vec<(&str, Vec<Badge>)> = Vec::new();

    for card in cards {
        let taken = (!card.iceboxed).then(|| {
            number = number.saturating_add(1);
            number
        });
        match card.block.as_deref() {
            Some(block) if block != first_open() => {
                if rest.iter().all(|(known, _)| *known != block) {
                    rest.push((block, badges(cards, block)));
                }
            }
            // Alt reaches 1 to 9 only, and the plate has room for one digit
            Some(_) | None => plates.push((card, taken.filter(|number| *number <= 9))),
        }
    }

    Rail { plates, rest }
}

fn rank(card: &Card) -> Option<Rank> {
    let group = card.group.as_deref().and_then(Group::from_key)?;

    Some(Rank {
        group,
        since: card.waiting_since.unwrap_or(u64::MAX),
    })
}

/// `list` in the order every sidebar shares (`ob_state::order`: group, longest wait, name). A list with a card that has no
/// rank keeps the server's order. The `held` card keeps the group and wait it had, so it stays where it is.
pub(crate) fn arranged(mut list: Vec<Card>, held: Option<&Card>) -> Vec<Card> {
    if let Some(held) = held
        && let Some(card) = list.iter_mut().find(|card| card.ws == held.ws)
    {
        card.group.clone_from(&held.group);
        card.block.clone_from(&held.block);
        card.waiting_since = held.waiting_since;
    }

    let ranked: Option<Vec<(&str, Rank)>> = list
        .iter()
        .map(|card| rank(card).map(|found| (card.ws.as_str(), found)))
        .collect();
    let Some(ranked) = ranked else {
        // A block gets one head, so its cards must stay together.
        list.sort_by_key(|card| {
            let block = card
                .group
                .as_deref()
                .and_then(Group::from_key)
                .map(Group::block);
            (block.is_none(), block)
        });
        return list;
    };
    let names: Vec<String> = order(&ranked, str::cmp)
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

    sorted
}

/// One palette command per configured button of the top panel, titled with its text or key.
pub(crate) fn buttons(top: &Top) -> Vec<Command> {
    top.buttons
        .iter()
        .map(|button| Command {
            title: format!("Button: {}", button.text.as_deref().unwrap_or(&button.key)),
            target: Target::Button(button.key.clone()),
        })
        .collect()
}

fn card(row: &SidebarRow, prs: Option<&Prs>) -> Card {
    Card {
        ws: row.ws.clone(),
        activity: Activity::from_name(row.agent.state.as_str()),
        claims: row.repos.iter().map(|claim| claim_of(claim, prs)).collect(),
        iceboxed: row.iceboxed,
        blocked: row.blocked,
        group: row.group.clone(),
        waiting_since: row.waiting_since,
        face: face(row),
        block: block_of(row.group.as_deref()),
        tasks: row
            .tasks
            .as_ref()
            .map(ob_task::counts_text)
            .filter(|text| !text.is_empty()),
    }
}

fn face(row: &SidebarRow) -> Face {
    let state = row.state.as_ref();

    Face {
        title: row.title.clone(),
        item: row.item.clone(),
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
        errors: row.turn.as_ref().and_then(|turn| turn.errors).unwrap_or(0),
    }
}

fn claim_of(claim: &RepoClaim, prs: Option<&Prs>) -> Claim {
    let ci = claim.pr.and_then(|number| {
        prs?.rows
            .iter()
            .find(|row| row.repo == claim.repo && row.number == number)
            .and_then(|row| row.ci.as_deref())
            .and_then(Ci::from_name)
    });
    Claim {
        repo: claim.repo.clone(),
        branch: claim.branch.clone(),
        pr: claim.pr,
        ci,
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Activity, Ci, ContextUse, Face, Priority, Progress};
    use ob_gui_api::{Command, Target};
    use ob_proto::gui::{Prs, Sidebar, Top};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use ob_state::Group;

    use super::{Badge, arranged, badges, block_name, block_of, buttons, cards, rail};

    #[test]
    fn the_rail_has_a_numbered_plate_per_card_that_needs_you_and_badges_for_the_rest() {
        let card = |ws: &str, group: &str, iceboxed: bool| ob_gui_api::Card {
            ws: ws.to_owned(),
            activity: Activity::Idle,
            claims: Vec::new(),
            iceboxed,
            blocked: false,
            group: Some(group.to_owned()),
            waiting_since: None,
            face: Face::default(),
            block: block_of(Some(group)),
            tasks: None,
        };
        let cards = [
            card("a", "waiting-for-input", false),
            card("b", "iceboxed", true),
            card("c", "ci-failing", false),
            card("d", "idle", false),
            card("e", "idle", false),
        ];

        let shown = rail(&cards);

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
                ("iceboxed", vec!["b".to_owned()]),
                ("idle", vec!["d".to_owned(), "e".to_owned()]),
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
                group: Some("waiting-for-input".to_owned()),
                waiting_since: None,
                face: Face::default(),
                block: block_of(Some("waiting-for-input")),
                tasks: None,
            })
            .collect();

        let numbers: Vec<_> = rail(&cards)
            .plates
            .iter()
            .map(|(_, number)| *number)
            .collect();

        assert_eq!(numbers[8..], [Some(9), None]);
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
        assert_eq!(first.map(|claim| claim.ci), Some(None));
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
                priority: Some(Priority {
                    name: "normal".to_owned(),
                    icon: "P".to_owned(),
                }),
                context: Some(ContextUse {
                    pct: 62,
                    compacted: false,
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
            group: Some(group.to_owned()),
            waiting_since: since,
            face: Face::default(),
            block: block_of(Some(group)),
            tasks: None,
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
                "Needs you",
                "Needs you",
                "Needs you",
                "Active",
                "Active",
                "Quiet",
                "Frozen"
            ]
        );
    }

    #[test]
    fn a_block_has_one_badge_per_state_in_list_order() {
        let list = [
            grouped("w1", "waiting-on-others", None),
            grouped("ask", "waiting-for-input", None),
            grouped("b1", "burning-tokens", None),
            grouped("w2", "waiting-on-others", None),
        ];
        let badge = |group, names: &[&str]| Badge {
            group,
            names: names.iter().map(|&name| name.to_owned()).collect(),
        };

        assert_eq!(
            badges(&list, "active"),
            [
                badge(Group::BurningTokens, &["b1"]),
                badge(Group::WaitingOnOthers, &["w1", "w2"]),
            ]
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
    fn a_list_with_an_unranked_card_keeps_the_servers_order() {
        let mut plain = grouped("a", "idle", None);
        plain.group = None;
        let list = arranged(vec![grouped("z", "burning-tokens", Some(1)), plain], None);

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
