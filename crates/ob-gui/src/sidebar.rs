//! The sidebar the window shows: ob-proto's `gui` models, read from the server, turned into the cards of `ob-gui-api`.

use ob_gui_api::{
    Activity, Card, Ci, Claim, Command, ContextUse, Face, Priority, Progress, Target,
};
use ob_proto::gui::{Prs, RepoClaim, Sidebar, SidebarRow, Top};
use ob_state::{Group, Rank, order};

/// The cards of `sidebar` in its order; a claim's PR takes its check result from `prs` when that lists it.
pub(crate) fn cards(sidebar: &Sidebar, prs: Option<&Prs>) -> Vec<Card> {
    let list: Vec<Card> = sidebar
        .workspaces
        .iter()
        .map(|row| card(row, prs))
        .collect();

    arranged(list)
}

/// The group of a card and how long it has waited; none when the server sent no group or one this build does not know.
fn rank(card: &Card) -> Option<Rank> {
    let group = card.group.as_deref().and_then(Group::from_key)?;

    Some(Rank {
        group,
        since: card.waiting_since.unwrap_or(u64::MAX),
    })
}

/// `list` in the order every sidebar shares (`ob_state::order`: group, longest wait, name). A list with a card that has no
/// rank keeps the server's order.
fn arranged(list: Vec<Card>) -> Vec<Card> {
    let ranked: Option<Vec<(&str, Rank)>> = list
        .iter()
        .map(|card| rank(card).map(|found| (card.ws.as_str(), found)))
        .collect();
    let Some(ranked) = ranked else {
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

/// The header above each card that starts a group (`Working (2)`); none for the others and for a list the server did not group.
pub(crate) fn group_headers(cards: &[Card]) -> Vec<Option<String>> {
    cards
        .iter()
        .enumerate()
        .map(|(at, card)| {
            let group = card.group.as_deref().and_then(Group::from_key)?;
            let before = at
                .checked_sub(1)
                .and_then(|previous| cards.get(previous))
                .and_then(|other| other.group.as_deref());

            if before == card.group.as_deref() {
                return None;
            }

            let count = cards
                .iter()
                .filter(|other| other.group == card.group)
                .count()
                .saturating_add(card.folded);
            let fold = if card.folded > 0 { " ▸" } else { "" };

            Some(format!("{} ({count}){fold}", group.label()))
        })
        .collect()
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
        folded: 0,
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

    use super::{arranged, buttons, cards, group_headers};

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
            folded: 0,
        }
    }

    #[test]
    fn grouped_cards_list_by_group_then_wait_then_name_and_get_headers() {
        let list = arranged(vec![
            grouped("idle", "idle", None),
            grouped("work-b", "working", Some(5)),
            grouped("ask-new", "waiting-for-input", Some(900)),
            grouped("props", "comment-proposals", Some(800)),
            grouped("ask-old", "waiting-for-input", Some(100)),
            grouped("work-a", "working", Some(5)),
        ]);
        let names: Vec<&str> = list.iter().map(|card| card.ws.as_str()).collect();
        let heads = group_headers(&list);

        assert_eq!(
            names,
            ["props", "ask-old", "ask-new", "work-a", "work-b", "idle"]
        );
        assert_eq!(
            heads,
            [
                Some("Comment proposals (1)".to_owned()),
                Some("Waiting for input (2)".to_owned()),
                None,
                Some("Working (2)".to_owned()),
                None,
                Some("Idle (1)".to_owned()),
            ]
        );
    }

    #[test]
    fn a_list_with_an_unranked_card_keeps_the_servers_order() {
        let mut plain = grouped("a", "idle", None);
        plain.group = None;
        let list = arranged(vec![grouped("z", "working", Some(1)), plain]);

        assert_eq!(
            list.iter().map(|card| card.ws.as_str()).collect::<Vec<_>>(),
            ["z", "a"]
        );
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
