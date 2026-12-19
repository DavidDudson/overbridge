//! What a chunk of input does to the pane, against a host that records what it was asked (literal expectations).

#[cfg(test)]
mod cases {
    use ob_sidebar::{ActionHost, BindingHost, Chunk, Entry, Footer, Input, ListLayout, Pane, Prompt, Scene, TabHost, Travel, ViewHost};
    use pretty_assertions::assert_eq;

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
        waiting: bool,
        orchestration: bool,
    }

    impl TabHost for Recorder {
        fn visit(&mut self, tab: &str) {
            self.calls.push(format!("visit {tab}"));
        }
        fn click(&mut self, tab: &str) {
            self.calls.push(format!("click {tab}"));
        }
        fn travel(&mut self, way: Travel, _list: &[Entry]) {
            self.calls.push(format!("travel {way:?}"));
        }
        fn go_next(&mut self) {
            self.calls.push("next".to_owned());
        }
        fn is_orchestration(&self, _tab: &str) -> bool {
            self.orchestration
        }
    }

    impl ActionHost for Recorder {
        fn open_artifacts(&mut self) -> Option<String> {
            self.calls.push("artifacts".to_owned());
            None
        }
        fn proposals_waiting(&mut self) -> bool {
            self.waiting
        }
        fn review(&mut self) -> Option<String> {
            self.calls.push("review".to_owned());
            None
        }
        fn freeze(&mut self) {
            self.calls.push("freeze".to_owned());
        }
        fn kill(&mut self) -> Option<String> {
            self.calls.push("kill".to_owned());
            None
        }
    }

    impl ViewHost for Recorder {
        fn toggle_layout(&mut self) {
            self.calls.push("layout".to_owned());
        }
        fn cycle_sort(&mut self) {
            self.calls.push("sort".to_owned());
        }
        fn cycle_group(&mut self) {
            self.calls.push("group".to_owned());
        }
        fn toggle_focus(&mut self) {
            self.calls.push("focus".to_owned());
        }
        fn reload_bindings(&mut self) {
            self.calls.push("reload".to_owned());
        }
    }

    impl BindingHost for Recorder {
        fn run_start(&mut self, repo: &str, id: &str) {
            self.calls.push(format!("start {repo} {id}"));
        }
        fn binding_press(&mut self, _key: &str) -> Option<Footer> {
            None
        }
        fn binding_feed(&mut self, _inputs: &[Input]) -> Footer {
            Footer::Idle
        }
        fn binding_busy(&self) -> bool {
            false
        }
    }

    fn entry(tab: &str) -> Entry {
        serde_json::from_value(serde_json::json!({ "tab": tab, "section": "workspaces", "glyph": "g", "label": tab })).expect("entry")
    }

    fn keys(text: &str) -> Vec<Input> {
        text.split(' ').map(|key| Input::Key { key: key.to_owned() }).collect()
    }

    /// Runs `chunk` against a three-card list where this pane is `w1`.
    fn run(pane: &mut Pane, host: &mut Recorder, chunk: &[Input], now_ms: f64) -> Chunk {
        let list = [entry("w1"), entry("w2"), entry("w3")];
        let heights = [1, 1, 1];
        let holds = ["repo-a".to_owned()];
        let scene = Scene {
            list: &list,
            own: "w1",
            height: 24,
            layout: ListLayout { offset: 0, heights: &heights, rows: 20, pinned: 0 },
            holds: &holds,
            now_ms,
        };

        pane.on_chunk(chunk, &scene, host)
    }

    #[test]
    fn q_quits_but_is_typed_in_an_open_prompt() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        assert_eq!(run(&mut pane, &mut host, &keys("n q"), 0.0), Chunk::Continue);
        assert_eq!(pane.footer(), &Footer::Prompt { prompt: Prompt { text: "q".to_owned(), ..Prompt::default() } });
        assert_eq!(run(&mut pane, &mut host, &keys("escape q"), 0.0), Chunk::Continue, "the cancel ends the chunk");
        assert_eq!(run(&mut pane, &mut host, &keys("q"), 0.0), Chunk::Quit);
    }

    #[test]
    fn a_new_workspace_id_alone_uses_the_one_repo_held() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("n 4 2 enter"), 0.0);

        assert_eq!(host.calls, ["start repo-a 42"]);
        assert_eq!(pane.footer(), &Footer::Busy { id: "42".to_owned(), verb: None });
    }

    #[test]
    fn the_kill_key_needs_two_presses_in_a_row_within_five_seconds() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("d"), 1000.0);
        assert!(matches!(pane.footer(), Footer::Error { message } if message.starts_with("press d again")));
        run(&mut pane, &mut host, &keys("j d"), 2000.0);
        assert!(host.calls.iter().all(|call| call != "kill"), "another key disarmed it");
        run(&mut pane, &mut host, &keys("d d"), 3000.0);
        assert_eq!(host.calls.last().map(String::as_str), Some("kill"));
    }

    #[test]
    fn digits_go_to_their_workspace_and_clicks_focus_the_card() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("2"), 0.0);
        run(&mut pane, &mut host, &[Input::Click { col: 3, row: 3 }], 0.0);
        run(&mut pane, &mut host, &keys("l"), 0.0);

        assert_eq!(host.calls, ["visit w2", "click w3", "travel Forward"]);
    }

    #[test]
    fn help_opens_scrolls_and_closes_and_reloads_the_bindings() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("?"), 0.0);
        assert_eq!(pane.help(), (true, 0));
        assert_eq!(host.calls, ["reload"]);
        run(&mut pane, &mut host, &keys("escape"), 0.0);
        assert_eq!(pane.help(), (false, 0));
    }

    #[test]
    fn freeze_and_review_answer_in_the_footer() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("R"), 0.0);
        assert_eq!(pane.footer(), &Footer::Error { message: "w1 has no proposals waiting".to_owned() });
        run(&mut pane, &mut host, &keys("z"), 0.0);
        assert_eq!(host.calls, ["freeze"]);
        assert!(matches!(pane.footer(), Footer::Busy { id, .. } if id == "w1"));
    }
}
