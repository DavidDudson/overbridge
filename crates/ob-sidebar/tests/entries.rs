//! The card list: orchestration tabs first, a fault card for a card that fails, checks from the queue.

#[cfg(test)]
mod cases {
    use ob_proto::agent::AgentState;
    use ob_sidebar::{
        Entry, EntrySource, HostError, OrchestrationTab, QueueView, Receipt, Section, Ticket,
        entries, orchestration_card, with_receipt,
    };
    use pretty_assertions::assert_eq;

    struct Fake;

    impl EntrySource for Fake {
        fn orchestration(&self, tab: &OrchestrationTab) -> Result<Entry, HostError> {
            if tab.tab == "@bad" {
                Err(HostError("no badge".to_owned()))
            } else {
                Ok(Entry {
                    tab: tab.tab.clone(),
                    section: Section::Orchestration,
                    label: tab.label.clone(),
                    ..Entry::default()
                })
            }
        }

        fn workspace(&self, ws: &str, section: Section) -> Result<Entry, HostError> {
            if ws == "broken" {
                Err(HostError("bad record".to_owned()))
            } else {
                Ok(Entry {
                    tab: ws.to_owned(),
                    section,
                    label: ws.to_owned(),
                    ..Entry::default()
                })
            }
        }
    }

    fn tab(name: &str, label: &str, pane: bool) -> OrchestrationTab {
        OrchestrationTab {
            tab: name.to_owned(),
            label: label.to_owned(),
            pane,
        }
    }

    fn ticket(ws: &str) -> Ticket {
        serde_json::from_value(serde_json::json!({ "ws": ws })).expect("ticket")
    }

    fn receipt() -> Receipt {
        Receipt {
            ms: 5.0,
            edits: 1,
            errors: 0,
        }
    }

    #[test]
    fn tabs_lead_and_a_failing_card_is_a_fault_card() {
        let ordered = [
            ("a".to_owned(), Section::Workspaces),
            ("broken".to_owned(), Section::Watching),
        ];
        let list = entries(
            &[
                tab("@root", "Orchestrator", false),
                tab("@bad", "Stats", true),
            ],
            &ordered,
            None,
            &Fake,
        );
        let seen: Vec<(&str, Section, Option<&str>, &str)> = list
            .iter()
            .map(|card| {
                (
                    card.tab.as_str(),
                    card.section,
                    card.fault.as_deref(),
                    card.label.as_str(),
                )
            })
            .collect();

        assert_eq!(
            seen,
            vec![
                ("@root", Section::Orchestration, None, "Orchestrator"),
                ("@bad", Section::Orchestration, Some("no badge"), "Stats"),
                ("a", Section::Workspaces, None, "a"),
                ("broken", Section::Watching, Some("bad record"), "broken")
            ]
        );
    }

    #[test]
    fn a_workspace_with_checks_in_the_queue_carries_the_counts() {
        let queue = QueueView {
            running: vec![ticket("a"), ticket("a")],
            waiting: vec![ticket("a")],
        };
        let list = entries(
            &[],
            &[
                ("a".to_owned(), Section::Workspaces),
                ("b".to_owned(), Section::Workspaces),
            ],
            Some(&queue),
            &Fake,
        );

        assert_eq!(
            list.iter()
                .map(|card| card.checks.map(|found| (found.running, found.waiting)))
                .collect::<Vec<_>>(),
            vec![Some((2, 1)), None]
        );
    }

    #[test]
    fn an_orchestrator_card_shows_its_last_turn_unless_it_is_working_or_has_a_pane() {
        let idle = Entry::default();
        let busy = Entry {
            state: Some(AgentState::Busy),
            ..Entry::default()
        };

        assert_eq!(
            [
                orchestration_card(&tab("@root", "o", false), idle.clone(), Some(receipt()))
                    .receipt,
                orchestration_card(&tab("@root", "o", false), busy, Some(receipt())).receipt,
                orchestration_card(&tab("@prs", "p", true), idle, Some(receipt())).receipt
            ],
            [Some(receipt()), None, None]
        );
    }

    #[test]
    fn only_the_selected_readable_resting_card_gets_a_receipt() {
        let cards = vec![
            Entry {
                tab: "a".to_owned(),
                ..Entry::default()
            },
            Entry {
                tab: "b".to_owned(),
                ..Entry::default()
            },
            Entry {
                tab: "b".to_owned(),
                fault: Some("x".to_owned()),
                ..Entry::default()
            },
            Entry {
                tab: "b".to_owned(),
                state: Some(AgentState::Busy),
                ..Entry::default()
            },
        ];
        let got: Vec<Option<Receipt>> = with_receipt(cards, "b", |_| Some(receipt()))
            .into_iter()
            .map(|card| card.receipt)
            .collect();

        assert_eq!(got, vec![None, Some(receipt()), None, None]);
    }
}
