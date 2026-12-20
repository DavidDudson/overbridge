//! The composed world: a poll and a key through one value, the focus from the multiplexer, and the repos a workspace holds.

mod common;

#[cfg(test)]
mod cases {
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use ob_proto::gui::StateCard;
    use ob_sidebar::{
        Decor, Decorated, Entry, Extras, Finish, Finished, HostError, Judge, Layout, Limits,
        Progress, Reaped, Section, Source, StateRead, ViewHost as _,
    };
    use ob_sidebar_run::{
        DiffSeeder, Digits, DrawReads, Drawing, Facts, MuxActions, MuxBindings, MuxTabs, Parts,
        Poll as _, Polling, Reach, Settled as _, Sidebar, Site, Throttle, Views,
    };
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

    fn tabs(list: &[Entry]) -> Vec<&str> {
        list.iter().map(|each| each.tab.as_str()).collect()
    }

    fn sidebar<'a>(
        mux: &'a super::common::Fake,
        meta: &'a std::path::Path,
        count: Rc<Cell<u32>>,
    ) -> Sidebar<'a, Reads, Judging, Adding> {
        let program = Box::leak(vec!["overbridge".to_owned()].into_boxed_slice());
        let site = Site {
            mux,
            meta,
            own: "a",
            cwd: "/",
            program,
            remove: Box::leak(Box::new(|_: &str| None)),
        };
        let facts = Facts {
            reload: Box::new(|| (Vec::new(), None)),
            item: Box::new(|| None),
            iceboxed: Box::new(|_| false),
            waiting: Box::new(|_| false),
            type_text: Box::new(|_, _| Ok(())),
            env: Vec::new(),
        };
        let next: &'a dyn Fn() = Box::leak(Box::new(|| {}));

        Sidebar::new(Parts {
            mux,
            own: "a".to_owned(),
            tabs: MuxTabs {
                mux,
                meta,
                own: "a",
                next,
            },
            actions: MuxActions::new(site),
            bindings: MuxBindings::new("a", meta, program, facts),
            views: Views::new(
                Layout::Wide,
                meta.join("layout.json"),
                Reach {
                    listed: Box::new(|_| Vec::new()),
                    reload: Box::new(|| {}),
                },
            ),
            polling: Polling::new(
                Reads {
                    count,
                    cards: vec![card("a", 2.0), card("b", 1.0)],
                },
                Judging,
                Adding,
                Box::new(|| vec!["rank".to_owned()]),
            ),
            throttle: Throttle::new(mux, meta.to_path_buf(), "a", 30_000, Box::new(|| 1_000)),
            drawing: Drawing::new(
                "a",
                None,
                "1.0.0".to_owned(),
                DrawReads {
                    now_ms: Box::new(|| 1.0),
                    offset_min: Box::new(|| 0.0),
                    tool_calls: Box::new(|_| None),
                    bound: Box::new(|| (ob_sidebar::BoundKeys::default(), None)),
                },
            ),
            diff: DiffSeeder::new(mux, "a", program, "/"),
            digits: Digits::new(meta),
        })
    }

    #[test]
    fn a_poll_and_a_sort_key_run_through_the_one_world() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut mux = super::common::Fake::new();

        mux.front = Some("b".to_owned());

        let mut world = sidebar(&mux, dir.path(), Rc::default());
        let mut shown = world.poll(&world.initial());

        assert_eq!(
            (tabs(&shown.list), world.focused().as_deref()),
            (vec!["a", "b"], Some("b"))
        );

        for _ in 0..3 {
            world.cycle_sort();
        }

        world.rearrange(&mut shown);

        assert_eq!(tabs(&shown.list), ["b", "a"]);
    }

    fn poll_once(mux: &super::common::Fake, meta: &std::path::Path) {
        let mut world = sidebar(mux, meta, Rc::default());

        world.poll(&world.initial());
    }

    #[test]
    fn only_the_focused_sidebar_publishes_its_numbers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("sidebar-digits.json");
        let mut mux = super::common::Fake::new();

        mux.front = Some("b".to_owned());

        poll_once(&mux, dir.path());
        assert!(!file.exists());

        mux.front = Some("a".to_owned());

        poll_once(&mux, dir.path());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap_or_default(),
            r#"{"a":1,"b":2}"#
        );
    }

    #[test]
    fn a_sort_key_republishes_the_numbers_the_cards_now_show() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("sidebar-digits.json");
        let mut mux = super::common::Fake::new();

        mux.front = Some("a".to_owned());

        let mut world = sidebar(&mux, dir.path(), Rc::default());
        let mut shown = world.poll(&world.initial());

        for _ in 0..3 {
            world.cycle_sort();
        }

        world.rearrange(&mut shown);

        assert_eq!(
            std::fs::read_to_string(&file).unwrap_or_default(),
            r#"{"b":1,"a":2}"#
        );
    }

    #[test]
    fn the_repos_a_workspace_holds_come_from_its_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mux = super::common::Fake::new();
        let world = sidebar(&mux, dir.path(), Rc::default());
        let state = json!({ "workspaces": { "a": { "repos": { "x": {}, "y": {} } }, "b": { "repos": { "z": {} } } } });

        assert_eq!(world.holds(&state), ["x", "y"]);
        assert_eq!(world.holds(&json!({})), Vec::<String>::new());
    }
}
