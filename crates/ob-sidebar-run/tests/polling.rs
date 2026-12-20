//! One poll through the views: the offered sorts and groups, the arranged list, and a key that rearranges without a new read.

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use ob_proto::gui::StateCard;
    use ob_sidebar::{
        Decor, Decorated, Entry, Extras, Finish, Finished, HostError, Judge, Layout, Limits, Model,
        Progress, Reaped, Section, Source, StateRead, ViewHost as _,
    };
    use ob_sidebar_run::{Polling, Presence, Reach, Views};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    struct Reads {
        count: Rc<Cell<u32>>,
        cards: Vec<Entry>,
    }

    impl Source for Reads {
        type State = Value;
        type Queue = ();

        fn read_state(&mut self, _last: &Value) -> Result<StateRead<Value>, HostError> {
            Ok(StateRead {
                state: json!({}),
                fault: None,
            })
        }
        fn tab_order(&mut self) -> Result<Vec<String>, HostError> {
            Ok(Vec::new())
        }
        fn queue(&mut self) -> Result<Option<()>, HostError> {
            Ok(None)
        }
        fn entries(
            &mut self,
            _order: &[String],
            _state: &Value,
            _queue: Option<&()>,
        ) -> Result<Vec<Entry>, HostError> {
            self.count.set(self.count.get().saturating_add(1));

            Ok(self.cards.clone())
        }
        fn finished_log(&mut self, _state: &Value) -> Result<Vec<Finished>, HostError> {
            Ok(Vec::new())
        }
    }

    struct Judging;

    impl Judge for Judging {
        fn reap(&mut self, _list: &[Entry]) -> Result<Reaped, HostError> {
            Ok(Reaped::default())
        }
        fn finish(&mut self, _stopped: &[String]) -> Result<BTreeMap<String, Finish>, HostError> {
            Ok(BTreeMap::new())
        }
        fn cards(&mut self) -> Result<BTreeMap<String, StateCard>, HostError> {
            Ok(BTreeMap::new())
        }
        fn progress(&mut self, _tab: &str, _card: &StateCard) -> Option<Progress> {
            None
        }
        fn is_orchestrator(&self, _tab: &str) -> bool {
            false
        }
    }

    struct Adding;

    impl Extras<Value> for Adding {
        fn decorate(
            &mut self,
            _list: &[Entry],
            _state: &Value,
        ) -> Result<Option<Decorated>, HostError> {
            Ok(None)
        }
        fn limits(&mut self) -> Result<Option<Limits>, HostError> {
            Ok(None)
        }
        fn working_hours(&mut self) -> Result<Option<Value>, HostError> {
            Ok(None)
        }
        fn errors(&mut self) -> Result<Option<String>, HostError> {
            Ok(None)
        }
    }

    fn card(tab: &str, rank: f64) -> Entry {
        let decor = Decor {
            sort: BTreeMap::from([("rank".to_owned(), rank)]),
            group: BTreeMap::new(),
            badges: Vec::new(),
        };

        Entry {
            tab: tab.to_owned(),
            section: Section::Workspaces,
            decor: Some(decor),
            ..Entry::default()
        }
    }

    fn model() -> Model<Value> {
        Model {
            list: Vec::new(),
            limits: None,
            working_hours: None,
            state: json!({}),
            finished: Vec::new(),
            fault: None,
            faults: Vec::new(),
            error_hint: None,
            decor_error: None,
        }
    }

    fn tabs(list: &[Entry]) -> Vec<&str> {
        list.iter().map(|each| each.tab.as_str()).collect()
    }

    #[test]
    fn a_poll_arranges_the_list_and_a_sort_key_rearranges_it_without_reading_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let count = Rc::new(Cell::new(0));
        let mut views = Views::new(
            Layout::Wide,
            dir.path().join("layout.json"),
            Reach {
                listed: Box::new(|_| Vec::new()),
                reload: Box::new(|| {}),
            },
        );
        let reads = Reads {
            count: Rc::clone(&count),
            cards: vec![card("a", 2.0), card("b", 1.0)],
        };
        let mut polling =
            Polling::new(reads, Judging, Adding, Box::new(|| vec!["rank".to_owned()]));

        let mut shown = polling.poll(&mut views, "a", &model());

        assert_eq!((tabs(&shown.list), count.get()), (vec!["a", "b"], 1));

        for _ in 0..3 {
            views.cycle_sort();
        }

        polling.rearrange(&views, "a", &mut shown);

        assert_eq!((tabs(&shown.list), count.get()), (vec!["b", "a"], 1));
    }

    #[test]
    fn a_sort_stays_only_while_its_decorator_is_configured() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut views = Views::new(
            Layout::Wide,
            dir.path().join("layout.json"),
            Reach {
                listed: Box::new(|_| Vec::new()),
                reload: Box::new(|| {}),
            },
        );
        let reads = Reads {
            count: Rc::default(),
            cards: vec![card("a", 2.0), card("b", 1.0)],
        };
        let mut polling =
            Polling::new(reads, Judging, Adding, Box::new(|| vec!["rank".to_owned()]));
        let first = polling.poll(&mut views, "a", &model());

        for _ in 0..3 {
            views.cycle_sort();
        }

        assert_eq!(views.sort().label(), "by rank");

        let mut gone = Polling::new(
            Reads {
                count: Rc::default(),
                cards: vec![card("a", 2.0)],
            },
            Judging,
            Adding,
            Box::new(Vec::new),
        );

        gone.poll(&mut views, "a", &first);

        assert_eq!(views.sort().label(), "a-z");
    }

    #[test]
    fn each_poll_beats_the_presence_and_a_poll_without_one_still_reads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut views = Views::new(
            Layout::Wide,
            dir.path().join("layout.json"),
            Reach {
                listed: Box::new(|_| Vec::new()),
                reload: Box::new(|| {}),
            },
        );
        let pings = Rc::new(Cell::new(0_u32));
        let mut polling = Polling::new(
            Reads {
                count: Rc::default(),
                cards: vec![card("a", 2.0)],
            },
            Judging,
            Adding,
            Box::new(Vec::new),
        )
        .with_presence(Presence::new(
            10_000,
            Box::new(|| 0),
            Box::new({
                let pings = Rc::clone(&pings);

                move || pings.set(pings.get() + 1)
            }),
        ));
        let first = polling.poll(&mut views, "a", &model());

        polling.poll(&mut views, "a", &first);

        assert_eq!((tabs(&first.list), pings.get()), (vec!["a"], 1));
    }
}
