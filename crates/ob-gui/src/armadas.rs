//! What the sidebar says of each armada, and the order its workspaces lead the list in.
use std::collections::BTreeSet;

use ob_gui_api::{ArmadaHead, Card, Token};
use ob_proto::gui::{ArmadaStatus, Armadas};
use ob_state::Group;

use crate::sidebar::{Arrangement, Decorations, arranged};
use crate::state_plate::PlateState;
use crate::workspace_card::one_line;

/// What a head's menu offers and whether it pauses; none once every item landed.
pub(crate) fn pause_entry(head: &ArmadaHead) -> Option<(&'static str, bool)> {
    (head.paused || !head.finished()).then_some(if head.paused {
        ("Resume", false)
    } else {
        ("Pause", true)
    })
}

/// The workspaces a removal left behind, from what it printed.
pub(crate) fn kept(said: &str) -> Option<String> {
    let kept: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("kept "))
        .collect();

    (!kept.is_empty()).then(|| kept.join("\n"))
}

/// The error of a failed action, after what it had already kept.
pub(crate) fn failed(error: &str, said: &str) -> String {
    kept(said).map_or_else(|| error.to_owned(), |kept| format!("{kept}\n{error}"))
}

/// The two ways an armada ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The grouping goes and the workspaces stay.
    Disband,
    /// The workspaces go too.
    Remove,
}

/// What the confirmation of an ending asks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) confirm: &'static str,
}

pub(crate) fn ending_ask(head: &ArmadaHead, ending: Ending) -> Ask {
    let name = &head.name;
    let spaces = match head.members.len() {
        0 => None,
        1 => Some("its workspace".to_owned()),
        count => Some(format!("its {count} workspaces")),
    };
    let (confirm, detail) = match (ending, spaces) {
        (Ending::Disband, None) => ("Disband", "The grouping goes.".to_owned()),
        (Ending::Disband, Some(spaces)) => (
            "Disband",
            format!("The grouping goes. Work carries on in {spaces}, paused or blocked included."),
        ),
        (Ending::Remove, None) => ("Remove", "It has no workspaces to remove.".to_owned()),
        (Ending::Remove, Some(spaces)) => (
            "Remove",
            format!(
                "Removes the armada and {spaces}, paused or blocked included. A workspace with unsaved work, or one you iceboxed, is kept. A kept paused one carries on. Pull requests stay open."
            ),
        ),
    };

    Ask {
        title: format!("{confirm} {name}?"),
        detail,
        confirm,
    }
}

/// `head`'s name with whether choosing it pauses, none if it takes neither.
pub(crate) fn pause_entry_of(head: &ArmadaHead) -> Option<(&str, bool)> {
    pause_entry(head).map(|(_, pause)| (head.name.as_str(), pause))
}

/// A workspace is a member of the first armada that names it in an item that has not landed.
pub(crate) fn heads(view: &Armadas) -> Vec<ArmadaHead> {
    view.armadas
        .iter()
        .fold(Vec::new(), |mut heads: Vec<ArmadaHead>, armada| {
            let count = |status: ArmadaStatus| {
                armada
                    .items
                    .iter()
                    .filter(|item| item.status == status)
                    .count()
            };
            let members: BTreeSet<String> = armada
                .items
                .iter()
                .filter(|item| !matches!(item.status, ArmadaStatus::Merged | ArmadaStatus::Dropped))
                .filter_map(|item| item.workspace.clone())
                .filter(|ws| !heads.iter().any(|head| head.members.contains(ws)))
                .collect();
            let focus = armada
                .focus
                .as_ref()
                .and_then(|key| armada.items.iter().find(|item| item.key == *key))
                .and_then(|item| item.workspace.clone())
                .filter(|ws| members.contains(ws));

            let stalls = armada
                .items
                .iter()
                .filter(|item| item.status == ArmadaStatus::Stalled)
                .filter_map(|item| {
                    let ws = item.workspace.clone()?;

                    Some((ws, one_line(item.reason.as_deref().unwrap_or_default())))
                })
                .collect();

            heads.push(ArmadaHead {
                stalls,
                focus,
                name: armada.name.replace(char::is_control, " "),
                created: armada.created_at.unwrap_or_default(),
                members,
                total: armada.items.len(),
                landed: count(ArmadaStatus::Merged).saturating_add(count(ArmadaStatus::Dropped)),
                pr_open: count(ArmadaStatus::PrOpen),
                running: count(ArmadaStatus::Running),
                stalled: count(ArmadaStatus::Stalled),
                paused: armada.paused,
            });
            heads
        })
}

/// The heads with a hovered workspace left where it was, listed under `kept` or under none.
pub(crate) fn holding(heads: &[ArmadaHead], ws: &str, kept: Option<&str>) -> Vec<ArmadaHead> {
    heads
        .iter()
        .map(|head| {
            let mut head = head.clone();

            head.members.remove(ws);
            if kept == Some(head.name.as_str()) {
                head.members.insert(ws.to_owned());
            }
            head
        })
        .collect()
}

fn group(card: &Card) -> Option<Group> {
    card.group.as_deref().and_then(Group::from_key)
}

fn urgency(card: &Card) -> (Group, u64) {
    (
        group(card).unwrap_or(Group::Iceboxed),
        card.waiting_since.unwrap_or(u64::MAX),
    )
}

/// Armada cards first, armada by armada with the list sort inside each, then the rest as `arranged` lays them out.
/// Armadas order by their most urgent workspace, finished ones last.
pub(crate) fn listed(
    list: Vec<Card>,
    held: Option<&Card>,
    how: &Arrangement,
    decor: &Decorations,
    armadas: &[ArmadaHead],
) -> (Vec<Card>, Vec<ArmadaHead>) {
    let (crews, rest): (Vec<Card>, Vec<Card>) = list.into_iter().partition(|card| {
        !card.review && armadas.iter().any(|head| head.members.contains(&card.ws))
    });
    // A decorator's grouping regroups only what is outside an armada.
    let within = Arrangement {
        sort: how.sort.clone(),
        grouping: None,
    };
    let crews = arranged(crews, held, &within, decor);
    let mut led: Vec<(ArmadaHead, Vec<Card>)> = armadas
        .iter()
        .map(|head| {
            let crew = crews
                .iter()
                .filter(|card| head.members.contains(&card.ws))
                .cloned()
                .collect();

            (head.clone(), crew)
        })
        .collect();

    led.sort_by_cached_key(|(head, crew)| {
        let most = crew.iter().map(urgency).min();

        (head.finished(), most.is_none(), most, head.name.clone())
    });

    let (heads, crews): (Vec<ArmadaHead>, Vec<Vec<Card>>) = led.into_iter().unzip();
    let cards = crews
        .into_iter()
        .flatten()
        .chain(arranged(rest, held, how, decor))
        .collect();

    (cards, heads)
}

fn crew<'a>(head: &'a ArmadaHead, cards: &'a [Card]) -> impl Iterator<Item = &'a Card> {
    cards.iter().filter(|card| head.members.contains(&card.ws))
}

/// Its workspaces that wait on the user; a stalled item is counted apart.
pub(crate) fn needs_you(head: &ArmadaHead, cards: &[Card]) -> usize {
    crew(head, cards)
        .filter(|card| {
            group(card).is_some_and(|group| {
                group.waits_on_user(card.face.logged_out) && group != Group::Stuck
            })
        })
        .count()
}

/// The configured colour of the state [`worst`] draws, as any card in that state carries it.
pub(crate) fn worst_ink(head: &ArmadaHead, cards: &[Card]) -> Option<Token> {
    let state = worst(head, cards);

    let own = cards
        .iter()
        .find(|card| group(card).map(PlateState::of) == Some(state))
        .and_then(|card| card.face.state_look.ink);

    // no card need be in that state, so every card carries the ones a flag can fall back on
    own.or_else(|| {
        let look = &cards.first()?.face.state_look;

        [
            (PlateState::Stuck, look.stuck),
            (PlateState::Idle, look.idle),
            (PlateState::Done, look.done),
        ]
        .into_iter()
        .find(|&(borrowed, _)| borrowed == state)?
        .1
    })
}

/// The plate of its worst state: stalled, then its most urgent workspace.
pub(crate) fn worst(head: &ArmadaHead, cards: &[Card]) -> PlateState {
    if head.stalled > 0 {
        return PlateState::Stuck;
    }

    crew(head, cards).filter_map(group).min().map_or_else(
        || {
            if head.finished() {
                PlateState::Done
            } else {
                PlateState::Idle
            }
        },
        PlateState::of,
    )
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{ArmadaHead, Card};
    use ob_proto::gui::Armadas;

    use super::{Ending, ending_ask, heads, holding, listed, needs_you, pause_entry, worst};
    use crate::sidebar::{Arrangement, Decorations, ListSort, cards};
    use crate::state_plate::PlateState;

    fn view(armadas: &serde_json::Value) -> Result<Armadas, serde_json::Error> {
        serde_json::from_value(serde_json::json!({ "armadas": armadas }))
    }

    fn item(id: u32, status: &str, ws: &str) -> serde_json::Value {
        serde_json::json!({"key": format!("app#{id}"), "repo": "app", "id": id.to_string(),
            "title": "t", "status": status, "workspace": ws})
    }

    fn armada(name: &str, items: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!({"name": name, "mode": "pr", "paused": false, "items": items})
    }

    fn list(rows: &[(&str, &str)]) -> Result<Vec<Card>, serde_json::Error> {
        let rows: Vec<_> = rows
            .iter()
            .map(|(ws, group)| {
                serde_json::json!({"ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                    "blocked": false, "group": group})
            })
            .collect();

        Ok(cards(
            &serde_json::from_value(serde_json::json!({ "workspaces": rows }))?,
            None,
        ))
    }

    fn names(cards: &[Card]) -> Vec<&str> {
        cards.iter().map(|card| card.ws.as_str()).collect()
    }

    #[test]
    fn a_removal_names_only_what_it_kept() {
        assert_eq!(
            super::kept("kept w-5: iceboxed\nremoved armada epic\n").as_deref(),
            Some("kept w-5: iceboxed")
        );
        assert_eq!(super::kept("removed armada epic\n"), None);
        assert_eq!(
            super::failed("no inbox", "kept w-5: iceboxed\n"),
            "kept w-5: iceboxed\nno inbox"
        );
        assert_eq!(super::failed("no inbox", ""), "no inbox");
    }

    #[test]
    fn an_ending_says_what_happens_to_the_workspaces() {
        let cases = [
            (Ending::Disband, 0, "The grouping goes."),
            (
                Ending::Disband,
                2,
                "The grouping goes. Work carries on in its 2 workspaces, paused or blocked included.",
            ),
            (Ending::Remove, 0, "It has no workspaces to remove."),
            (
                Ending::Remove,
                1,
                "Removes the armada and its workspace, paused or blocked included. A workspace with unsaved work, or one you iceboxed, is kept. A kept paused one carries on. Pull requests stay open.",
            ),
        ];

        for (ending, members, detail) in cases {
            let head = ArmadaHead {
                name: "night".to_owned(),
                members: (0..members).map(|at| format!("w{at}")).collect(),
                ..ArmadaHead::default()
            };

            assert_eq!(ending_ask(&head, ending).detail, detail);
        }
    }

    fn head_names(heads: &[ArmadaHead]) -> Vec<&str> {
        heads.iter().map(|head| head.name.as_str()).collect()
    }

    #[test]
    fn a_head_counts_its_items_and_keeps_only_unlanded_workspaces() -> Result<(), serde_json::Error>
    {
        let view = view(&serde_json::json!([
            armada(
                "a",
                &[
                    item(1, "merged", "gone"),
                    item(2, "dropped", "out"),
                    item(3, "running", "one"),
                    item(4, "stalled", "two"),
                    item(5, "pr-open", "three")
                ]
            ),
            armada("b", &[item(6, "running", "one")]),
        ]))?;

        let found = heads(&view);
        let first = &found[0];

        assert_eq!(
            (
                first.total,
                first.landed,
                first.running,
                first.stalled,
                first.pr_open
            ),
            (5, 2, 1, 1, 1)
        );
        assert_eq!(first.stalls.keys().collect::<Vec<_>>(), ["two"]);
        assert_eq!(
            first.members.iter().collect::<Vec<_>>(),
            ["one", "three", "two"]
        );
        assert_eq!(found[1].members.len(), 0);
        Ok(())
    }

    #[test]
    fn a_head_names_the_workspace_of_its_unlanded_focus_item() -> Result<(), serde_json::Error> {
        let focused = |name, focus, status| {
            serde_json::json!({"name": name, "mode": "pr", "paused": false, "focus": focus,
                "items": [item(1, status, name)]})
        };
        let view = view(&serde_json::json!([
            focused("a", "app#1", "running"),
            focused("b", "app#1", "merged"),
            focused("c", "app#9", "running"),
        ]))?;

        let found: Vec<Option<String>> = heads(&view).into_iter().map(|head| head.focus).collect();

        assert_eq!(found, [Some("a".to_owned()), None, None]);
        Ok(())
    }

    #[test]
    fn a_logged_out_member_waits_on_you() -> Result<(), serde_json::Error> {
        let found = heads(&view(&serde_json::json!([armada(
            "a",
            &[item(1, "running", "asleep"), item(2, "running", "expired")]
        )]))?);
        let mut cards = list(&[("asleep", "paused"), ("expired", "paused")])?;

        for card in cards.iter_mut().filter(|card| card.ws == "expired") {
            card.face.logged_out = true;
        }

        assert_eq!(needs_you(&found[0], &cards), 1);
        Ok(())
    }

    #[test]
    fn a_hovered_workspace_stays_under_the_head_it_was_under() -> Result<(), serde_json::Error> {
        let after = heads(&view(&serde_json::json!([
            armada("a", &[item(1, "merged", "one")]),
            armada("b", &[item(2, "running", "two")]),
        ]))?);
        let members = |kept| -> Vec<Vec<String>> {
            holding(&after, "two", kept)
                .into_iter()
                .map(|head| head.members.into_iter().collect())
                .collect()
        };

        assert_eq!(members(Some("a")), [vec!["two".to_owned()], Vec::new()]);
        assert_eq!(members(None), [Vec::<String>::new(), Vec::new()]);
        Ok(())
    }

    #[test]
    fn a_head_offers_to_pause_or_resume_until_it_finishes() {
        let head = |paused, landed| ArmadaHead {
            total: 2,
            landed,
            paused,
            ..ArmadaHead::default()
        };

        assert_eq!(pause_entry(&head(false, 0)), Some(("Pause", true)));
        assert_eq!(pause_entry(&head(true, 1)), Some(("Resume", false)));
        assert_eq!(pause_entry(&head(true, 2)), Some(("Resume", false)));
        assert_eq!(pause_entry(&head(false, 2)), None);
    }

    #[test]
    fn armadas_lead_by_urgency_with_the_sort_inside_each_and_finished_ones_last()
    -> Result<(), serde_json::Error> {
        let found = heads(&view(&serde_json::json!([
            armada("done", &[item(1, "merged", "old")]),
            armada("calm", &[item(2, "running", "d"), item(3, "running", "a")]),
            armada("urgent", &[item(4, "running", "c")]),
        ]))?);
        let list = list(&[
            ("old", "idle"),
            ("a", "idle"),
            ("b", "waiting-for-input"),
            ("c", "waiting-for-input"),
            ("d", "burning-tokens"),
        ])?;
        let by_name = Arrangement {
            sort: ListSort::Name,
            grouping: None,
        };

        let (cards, order) = listed(list, None, &by_name, &Decorations::default(), &found);

        assert_eq!(head_names(&order), ["urgent", "calm", "done"]);
        assert_eq!(names(&cards), ["c", "d", "a", "b", "old"]);
        assert_eq!(needs_you(&order[0], &cards), 1);
        assert_eq!(worst(&order[1], &cards), PlateState::BurningTokens);
        assert_eq!(worst(&order[2], &cards), PlateState::Done);
        Ok(())
    }
}
