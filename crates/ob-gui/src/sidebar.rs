//! The sidebar the window shows: ob-proto's `gui` models, read from the server, turned into the cards of `ob-gui-api`.

use ob_gui_api::{Activity, Card, Ci, Claim, Command, Target};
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
        block: block_of(row.group.as_deref()),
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
    use ob_gui_api::{Activity, Ci};
    use ob_gui_api::{Command, Target};
    use ob_proto::gui::{Prs, Sidebar, Top};
    use pretty_assertions::assert_eq;

    use ob_state::Group;

    use super::{Badge, arranged, badges, block_name, block_of, buttons, cards};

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
        let first = list.first().and_then(|card| card.claims.first());
        assert_eq!(first.map(|claim| claim.pr), Some(Some(7)));
        assert_eq!(first.map(|claim| claim.ci), Some(None));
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
            block: block_of(Some(group)),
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
                grouped("work-b", "working", Some(5)),
                grouped("ask-new", "waiting-for-input", Some(900)),
                grouped("props", "comment-proposals", Some(800)),
                grouped("ask-old", "waiting-for-input", Some(100)),
                grouped("work-a", "working", Some(5)),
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
            grouped("b1", "working", None),
            grouped("w2", "waiting-on-others", None),
        ];
        let badge = |group, names: &[&str]| Badge {
            group,
            names: names.iter().map(|&name| name.to_owned()).collect(),
        };

        assert_eq!(
            badges(&list, "active"),
            [
                badge(Group::Working, &["b1"]),
                badge(Group::WaitingOnOthers, &["w1", "w2"]),
            ]
        );
    }

    #[test]
    fn a_held_card_keeps_the_group_it_had() {
        let held = grouped("b", "working", Some(2));
        let list = arranged(
            vec![
                grouped("a", "working", Some(1)),
                grouped("b", "comment-proposals", Some(9)),
                grouped("c", "working", Some(3)),
            ],
            Some(&held),
        );

        assert_eq!(names(&list), ["a", "b", "c"]);
        assert_eq!(
            list.iter()
                .filter(|card| card.group.as_deref() == Some("working"))
                .count(),
            3
        );
    }

    #[test]
    fn a_list_with_an_unranked_card_keeps_the_servers_order() {
        let mut plain = grouped("a", "idle", None);
        plain.group = None;
        let list = arranged(vec![grouped("z", "working", Some(1)), plain], None);

        assert_eq!(
            list.iter().map(|card| card.ws.as_str()).collect::<Vec<_>>(),
            ["z", "a"]
        );
    }

    #[test]
    fn a_group_this_build_does_not_know_never_splits_a_block() {
        let list = arranged(
            vec![
                grouped("a", "working", Some(1)),
                grouped("new", "a-later-group", None),
                grouped("b", "working", Some(2)),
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
