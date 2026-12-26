//! The pane over a fake world: what an input and a tick do, and what a draw shows.

#[cfg(test)]
mod cases {
    use ob_pane::{Flow, Input, Pane as _, Size};
    use ob_sidebar::{
        ActionHost, BindingHost, CardView, Entry, Footer, HelpGroup, Input as SideInput, Model,
        Section, TabHost, Travel, ViewHost,
    };
    use ob_sidebar_run::{App, Look, Looks, Poll, Settled};
    use pretty_assertions::assert_eq;

    #[derive(Debug, Default)]
    struct Fake {
        visited: Vec<String>,
        polls: usize,
        away: bool,
    }

    impl TabHost for Fake {
        fn visit(&mut self, tab: &str) {
            self.visited.push(tab.to_owned());
        }
        fn click(&mut self, tab: &str) {
            self.visited.push(format!("click {tab}"));
        }
        fn travel(&mut self, _way: Travel, _list: &[Entry]) {}
        fn go_next(&mut self) {}
        fn is_orchestration(&self, _tab: &str) -> bool {
            false
        }
    }

    impl ActionHost for Fake {
        fn open_artifacts(&mut self) -> Option<String> {
            None
        }
        fn proposals_waiting(&mut self) -> bool {
            false
        }
        fn review(&mut self) -> Option<String> {
            None
        }
        fn freeze(&mut self) {}
        fn kill(&mut self) -> Option<String> {
            None
        }
    }

    impl ViewHost for Fake {
        fn toggle_layout(&mut self) {}
        fn cycle_sort(&mut self) {}
        fn cycle_group(&mut self) {}
        fn toggle_focus(&mut self) {}
        fn toggle_fold(&mut self, _group: &str) {}
        fn reload_bindings(&mut self) {}
    }

    impl BindingHost for Fake {
        fn run_start(&mut self, _repo: &str, _id: &str) {}
        fn binding_press(&mut self, _key: &str) -> Option<Footer> {
            None
        }
        fn binding_feed(&mut self, _inputs: &[SideInput]) -> Footer {
            Footer::Idle
        }
        fn binding_busy(&self) -> bool {
            false
        }
    }

    fn entry(tab: &str) -> Entry {
        Entry {
            tab: tab.to_owned(),
            section: Section::Workspaces,
            label: tab.to_owned(),
            ..Entry::default()
        }
    }

    impl Poll for Fake {
        type State = ();

        fn initial(&self) -> Model<()> {
            Model {
                list: Vec::new(),
                limits: None,
                working_hours: None,
                state: (),
                finished: Vec::new(),
                fault: None,
                faults: Vec::new(),
                error_hint: None,
                decor_error: None,
            }
        }
        fn poll(&mut self, last: &Model<()>) -> Model<()> {
            self.polls = self.polls.saturating_add(1);

            Model {
                list: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"]
                    .map(entry)
                    .to_vec(),
                ..last.clone()
            }
        }
        fn holds(&self, _state: &()) -> Vec<String> {
            Vec::new()
        }
        fn rearrange(&mut self, _model: &mut Model<()>) {}
    }

    impl Look for Fake {
        fn now_ms(&self) -> f64 {
            1_800_000_000_000.0
        }
        fn view(&self, _expanded: bool) -> CardView {
            CardView {
                now: 1_800_000_000_000.0,
                ..CardView::default()
            }
        }
        fn looks(&self, _width: usize) -> Looks {
            Looks {
                version: "v1".to_owned(),
                ..Looks::default()
            }
        }
        fn help(&self) -> Vec<HelpGroup> {
            Vec::new()
        }
    }

    impl Settled for Fake {
        fn focused(&self) -> Option<String> {
            Some(if self.away { "z" } else { "b" }.to_owned())
        }
        fn finished(&mut self) -> Option<Footer> {
            None
        }
    }

    const SIZE: Size = Size {
        height: 20,
        width: 40,
    };

    fn key(name: &str) -> Input {
        Input::Key(name.to_owned())
    }

    fn drawn() -> App<Fake> {
        let mut app = App::new(Fake::default(), "b");

        app.tick();
        app.render(SIZE);

        app
    }

    #[test]
    fn a_tick_polls_and_a_draw_fills_the_pane() {
        let app = drawn();
        let rows = app.render(SIZE);

        assert_eq!(rows.len(), SIZE.height);
        assert!(
            rows.iter().any(|row| row.contains('b')),
            "the second card is drawn"
        );
        assert_eq!(app.into_world().polls, 1);
    }

    #[test]
    fn a_wake_polls_a_shown_tab_but_not_a_hidden_one() {
        let mut shown = drawn();

        shown.woken();
        assert_eq!(shown.into_world().polls, 2);

        let mut hidden = App::new(
            Fake {
                away: true,
                ..Fake::default()
            },
            "b",
        );

        hidden.woken();
        assert_eq!(hidden.into_world().polls, 0);
    }

    #[test]
    fn a_wake_does_not_end_the_wait_of_a_held_digit() {
        let mut app = drawn();

        app.on_input(&key("1"), SIZE);
        app.tick();
        app.woken();
        assert!(
            app.into_world().visited.is_empty(),
            "a wake is not the timer's second tick"
        );
    }

    #[test]
    fn keys_quit_go_to_a_tab_or_open_the_prompt() {
        let mut app = drawn();

        assert_eq!(app.on_input(&key("q"), SIZE), Flow::Quit);
        assert_eq!(app.on_input(&key("j"), SIZE), Flow::Stay);
        assert_eq!(app.on_input(&key("n"), SIZE), Flow::Stay);
        assert!(
            app.render(SIZE)
                .iter()
                .any(|row| row.contains("new workspace: ")),
            "the prompt shows"
        );
        assert_eq!(app.into_world().visited, ["c"]);
    }

    #[test]
    fn a_digit_held_through_a_tick_goes_to_its_tab() {
        let mut app = drawn();

        app.on_input(&key("1"), SIZE);
        app.tick();
        assert!(
            app.into_world().visited.is_empty(),
            "a digit might be the first of two"
        );

        let mut app = drawn();

        app.on_input(&key("1"), SIZE);
        app.tick();
        app.tick();
        assert_eq!(app.into_world().visited, ["a"]);
    }
}
