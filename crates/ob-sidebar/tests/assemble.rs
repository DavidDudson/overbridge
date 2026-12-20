//! A workspace's card from the facts its readers found.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;

    use ob_proto::agent::AgentState;
    use ob_sidebar::{
        CardFacts, CardSource, Entry, Gauge, HostError, Section, TopCache, guarded_entry,
        review_note, workspace_entry,
    };
    use pretty_assertions::assert_eq;

    const NOW: f64 = 1_800_000_000_000.0;

    /// A local review as the note reads it: when, how many findings, how many fixed.
    type Review = (f64, u64, Option<u64>);

    /// A source that answers one agent state and logs what it was asked.
    struct Fake {
        state: Option<AgentState>,
        broken: bool,
        calls: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(state: Option<AgentState>) -> Self {
            Self {
                state,
                broken: false,
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl CardSource for Fake {
        fn entry_for(&self, tab: &str, section: Section, label: &str) -> Result<Entry, HostError> {
            self.calls.borrow_mut().push(format!("entry {label}"));

            if self.broken {
                return Err(HostError("agent record: bad json".to_owned()));
            }

            Ok(Entry {
                tab: tab.to_owned(),
                section,
                glyph: "g".to_owned(),
                label: label.to_owned(),
                state: self.state.clone(),
                ..Entry::default()
            })
        }

        fn gauge(&self, _ws: &str) -> Result<Option<Gauge>, HostError> {
            self.calls.borrow_mut().push("gauge".to_owned());

            Ok(Some(Gauge {
                pct: 62,
                compacted: false,
            }))
        }

        fn tooling(&self, _ws: &str) -> Result<bool, HostError> {
            self.calls.borrow_mut().push("tooling".to_owned());

            Ok(true)
        }
    }

    fn cache(headline: &str, at: Option<f64>) -> TopCache {
        let mut found = TopCache {
            at,
            ..TopCache::default()
        };

        found.head.headline = Some(headline.to_owned());

        found
    }

    fn build(fake: &Fake, facts: &CardFacts) -> Entry {
        workspace_entry(
            "w1",
            Section::Workspaces,
            None,
            &CardFacts {
                now_ms: NOW,
                ..facts.clone()
            },
            fake,
        )
        .expect("entry")
    }

    #[test]
    fn a_bad_record_is_a_fault_card_and_reads_nothing() {
        let fake = Fake::new(None);
        let card = workspace_entry(
            "w1",
            Section::Watching,
            Some("no repos"),
            &CardFacts::default(),
            &fake,
        )
        .expect("entry");

        assert_eq!(
            (
                card.fault.as_deref(),
                card.label.as_str(),
                card.section,
                fake.calls.borrow().len()
            ),
            (Some("no repos"), "w1", Section::Watching, 0)
        );
    }

    #[test]
    fn the_label_and_item_id_come_from_the_headline() {
        let fake = Fake::new(None);
        let card = build(
            &fake,
            &CardFacts {
                cache: cache("ENG-12 feat: add dark mode", Some(NOW)),
                ..CardFacts::default()
            },
        );

        assert_eq!(
            (card.label.as_str(), card.item_id.as_deref(), card.stale),
            ("ENG-12: add dark mode", Some("ENG-12"), false)
        );
    }

    #[test]
    fn an_admin_workspace_is_marked() {
        let card = build(
            &Fake::new(None),
            &CardFacts {
                admin: true,
                ..CardFacts::default()
            },
        );

        assert_eq!((card.admin, card.label.as_str()), (true, "[admin] w1"));
    }

    #[test]
    fn only_a_working_card_reads_its_gauge() {
        let table: [(Option<AgentState>, &[&str], bool); 3] = [
            (
                Some(AgentState::Busy),
                &["entry w1", "gauge", "tooling"],
                true,
            ),
            (Some(AgentState::Idle), &["entry w1"], false),
            (None, &["entry w1"], false),
        ];

        for (state, calls, gauged) in table {
            let fake = Fake::new(state.clone());
            let card = build(&fake, &CardFacts::default());

            assert_eq!(
                (
                    fake.calls.borrow().clone(),
                    card.gauge.is_some(),
                    card.tooling
                ),
                (
                    calls
                        .iter()
                        .map(|call| (*call).to_owned())
                        .collect::<Vec<_>>(),
                    gauged,
                    gauged
                ),
                "for {state:?}"
            );
        }
    }

    #[test]
    fn a_cache_fault_hides_the_hints_and_the_age() {
        let facts = CardFacts {
            cache: TopCache {
                priority_icon: Some("P".to_owned()),
                ..cache("12 x", Some(1.0))
            },
            cache_fault: Some("top cache: bad".to_owned()),
            idle_hint: Some("draft PRs idle 9d".to_owned()),
            ..CardFacts::default()
        };
        let card = build(&Fake::new(None), &facts);

        assert_eq!(
            (
                card.fault.as_deref(),
                card.stale,
                card.idle_hint,
                card.priority_icon
            ),
            (Some("top cache: bad"), false, None, None)
        );
    }

    #[test]
    fn a_healthy_old_cache_is_stale_and_keeps_its_hints() {
        let facts = CardFacts {
            cache: TopCache {
                priority_icon: Some("P".to_owned()),
                ..cache("12 x", Some(NOW - 900_001.0))
            },
            idle_hint: Some("draft PRs idle 9d".to_owned()),
            ..CardFacts::default()
        };
        let card = build(&Fake::new(None), &facts);

        assert_eq!(
            (
                card.stale,
                card.idle_hint.as_deref(),
                card.priority_icon.as_deref()
            ),
            (true, Some("draft PRs idle 9d"), Some("P"))
        );
    }

    #[test]
    fn the_record_marks_land_on_the_card() {
        let facts = CardFacts {
            remove_error: Some("busy".to_owned()),
            removal_blocked: Some("merged-unsaved".to_owned()),
            cleanup: Some("done".to_owned()),
            local_review: Some("look".to_owned()),
            review_line: Some("review s#1 · ready".to_owned()),
            local_note: "last review: 1 finding, 2m ago".to_owned(),
            priority_stuck: true,
            asleep: true,
            ..CardFacts::default()
        };
        let card = build(&Fake::new(None), &facts);

        assert_eq!(
            (
                card.error.as_deref(),
                card.blocked.as_deref(),
                card.cleanup.as_deref(),
                card.local_review.as_deref(),
                card.task.as_deref(),
                card.local_note.as_deref(),
                card.marks.priority_stuck,
                card.marks.asleep
            ),
            (
                Some("busy"),
                Some("merged-unsaved"),
                Some("done"),
                Some("look"),
                Some("review s#1 · ready"),
                Some("last review: 1 finding, 2m ago"),
                true,
                true
            )
        );
    }

    #[test]
    fn an_unreadable_agent_is_a_fault_card_that_keeps_its_place() {
        let fake = Fake {
            broken: true,
            ..Fake::new(None)
        };
        let built = workspace_entry("w1", Section::Reviews, None, &CardFacts::default(), &fake);
        let card = guarded_entry("w1", Section::Reviews, None, built);

        assert_eq!(
            (
                card.fault.as_deref(),
                card.section,
                card.label.as_str(),
                card.glyph.as_str()
            ),
            (
                Some("agent record: bad json"),
                Section::Reviews,
                "w1",
                "\u{b7}"
            )
        );
    }

    #[test]
    fn the_review_note_reads_its_age() {
        let table: [(Option<Review>, &str); 5] = [
            (None, ""),
            (
                Some((NOW - 120_000.0, 1, None)),
                "last review: 1 finding, 2m ago",
            ),
            (
                Some((NOW - 3_600_000.0, 3, Some(2))),
                "last review: 3 findings, 2 fixed, 1h ago",
            ),
            (
                Some((NOW - 172_800_000.0, 0, Some(0))),
                "last review: 0 findings, 0 fixed, 2d ago",
            ),
            (
                Some((NOW + 5_000.0, 2, None)),
                "last review: 2 findings, 0m ago",
            ),
        ];

        for (review, want) in table {
            assert_eq!(review_note(review, NOW), want);
        }
    }
}
