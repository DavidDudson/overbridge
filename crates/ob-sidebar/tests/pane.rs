//! What a chunk of input does to the pane, against a host that records what it was asked (literal expectations).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        ActionHost, BindingHost, Chunk, Entry, Footer, Input, ListLayout, Pane, Prompt, Scene,
        TabHost, Travel, ViewHost,
    };
    use pretty_assertions::assert_eq;

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
        waiting: bool,
        orchestration: bool,
        bound_key: Option<String>,
        binding_busy: bool,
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
        fn toggle_fold(&mut self, group: &str) {
            self.calls.push(format!("fold {group}"));
        }
        fn reload_bindings(&mut self) {
            self.calls.push("reload".to_owned());
        }
    }

    impl BindingHost for Recorder {
        fn run_start(&mut self, repo: &str, id: &str) {
            self.calls.push(format!("start {repo} {id}"));
        }
        fn binding_press(&mut self, key: &str) -> Option<Footer> {
            self.calls.push(format!("binding {key}"));
            (self.bound_key.as_deref() == Some(key)).then(|| Footer::Note {
                message: "bound".to_owned(),
            })
        }
        fn binding_feed(&mut self, _inputs: &[Input]) -> Footer {
            self.calls.push("binding feed".to_owned());
            Footer::Idle
        }
        fn binding_busy(&self) -> bool {
            self.binding_busy
        }
    }

    fn entry(tab: &str) -> Entry {
        serde_json::from_value(
            serde_json::json!({ "tab": tab, "section": "workspaces", "glyph": "g", "label": tab }),
        )
        .expect("entry")
    }

    fn keys(text: &str) -> Vec<Input> {
        text.split(' ')
            .map(|key| Input::Key {
                key: key.to_owned(),
            })
            .collect()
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
            layout: ListLayout {
                offset: 0,
                heights: &heights,
                rows: 20,
                pinned: 0,
            },
            holds: &holds,
            now_ms,
        };

        pane.on_chunk(chunk, &scene, host)
    }

    #[test]
    fn q_quits_but_is_typed_in_an_open_prompt() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        assert_eq!(
            run(&mut pane, &mut host, &keys("n q"), 0.0),
            Chunk::Continue
        );
        assert_eq!(
            pane.footer(),
            &Footer::Prompt {
                prompt: Prompt {
                    text: "q".to_owned(),
                    ..Prompt::default()
                }
            }
        );
        assert_eq!(
            run(&mut pane, &mut host, &keys("escape q"), 0.0),
            Chunk::Continue,
            "the cancel ends the chunk"
        );
        assert_eq!(run(&mut pane, &mut host, &keys("q"), 0.0), Chunk::Quit);
    }

    #[test]
    fn a_new_workspace_id_alone_uses_the_one_repo_held() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("n 4 2 enter"), 0.0);

        assert_eq!(host.calls, ["start repo-a 42"]);
        assert_eq!(
            pane.footer(),
            &Footer::Busy {
                id: "42".to_owned(),
                verb: None
            }
        );
    }

    #[test]
    fn the_kill_key_needs_two_presses_in_a_row_and_disarms_on_other_keys() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("d"), 1000.0);
        assert!(
            matches!(pane.footer(), Footer::Error { message } if message.starts_with("Press d again"))
        );
        run(&mut pane, &mut host, &keys("j d"), 2000.0);
        assert!(
            host.calls.iter().all(|call| call != "kill"),
            "another key disarmed it"
        );
        run(&mut pane, &mut host, &keys("d d"), 3000.0);
        assert_eq!(host.calls.last().map(String::as_str), Some("kill"));
    }

    #[test]
    fn the_fold_key_folds_the_group_of_the_own_tab() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("c"), 0.0);

        assert_eq!(host.calls.last().map(String::as_str), Some("fold idle"));
    }

    #[test]
    fn digits_go_to_their_workspace_and_clicks_focus_the_card() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("2"), 0.0);
        run(
            &mut pane,
            &mut host,
            &[Input::Click { col: 3, row: 3 }],
            0.0,
        );
        run(&mut pane, &mut host, &keys("l"), 0.0);

        assert_eq!(
            host.calls,
            [
                "binding 2",
                "visit w2",
                "click w3",
                "binding l",
                "travel Forward"
            ]
        );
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
        assert_eq!(
            pane.footer(),
            &Footer::Error {
                message: "w1 has no proposals waiting".to_owned()
            }
        );
        run(&mut pane, &mut host, &keys("z"), 0.0);
        assert_eq!(host.calls, ["freeze"]);
        assert!(matches!(pane.footer(), Footer::Busy { id, .. } if id == "w1"));
    }

    #[test]
    fn a_kill_after_the_window_arms_again_and_busy_or_orchestration_refuse() {
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        run(&mut pane, &mut host, &keys("d"), 1000.0);
        run(&mut pane, &mut host, &keys("d"), 7000.0);
        assert_eq!(
            host.calls,
            Vec::<String>::new(),
            "the second press came too late"
        );

        host.orchestration = true;
        run(&mut pane, &mut host, &keys("d"), 8000.0);
        assert!(
            matches!(pane.footer(), Footer::Error { message } if message.contains("orchestration tab"))
        );
        assert_eq!(host.calls, Vec::<String>::new());
    }

    #[test]
    fn review_with_proposals_waiting_spawns_and_freeze_refuses_an_orchestration_tab() {
        let (mut pane, mut host) = (
            Pane::default(),
            Recorder {
                waiting: true,
                ..Recorder::default()
            },
        );

        run(&mut pane, &mut host, &keys("R"), 0.0);
        assert_eq!(host.calls, ["review"]);

        host.orchestration = true;
        run(&mut pane, &mut host, &keys("z"), 0.0);
        assert!(
            matches!(pane.footer(), Footer::Error { message } if message.contains("can be iceboxed"))
        );
        assert_eq!(host.calls, ["review"]);
    }

    #[test]
    fn a_held_digit_commits_to_its_workspace_only_while_this_tab_is_focused() {
        let list: Vec<Entry> = (1..=12)
            .map(|number| entry(&format!("w{number}")))
            .collect();
        let heights = [1; 12];
        let scene = Scene {
            list: &list,
            own: "w3",
            height: 24,
            layout: ListLayout {
                offset: 0,
                heights: &heights,
                rows: 20,
                pinned: 0,
            },
            holds: &[],
            now_ms: 0.0,
        };
        let (mut pane, mut host) = (Pane::default(), Recorder::default());

        pane.on_chunk(&keys("1"), &scene, &mut host);
        assert_eq!(
            pane.pending(),
            "1",
            "a second digit could still make 10 to 12"
        );
        pane.commit(&scene, Some("w2"), &mut host);
        assert_eq!(pane.pending(), "");
        assert_eq!(
            host.calls,
            ["binding 1"],
            "another tab has focus, so nothing is visited"
        );

        pane.on_chunk(&keys("1"), &scene, &mut host);
        pane.commit(&scene, Some("w3"), &mut host);
        assert_eq!(host.calls.last().map(String::as_str), Some("visit w1"));
    }

    #[test]
    fn a_binding_takes_its_key_a_busy_footer_defers_and_a_binding_prompt_gets_the_chunk() {
        let (mut pane, mut host) = (
            Pane::default(),
            Recorder {
                bound_key: Some("x".to_owned()),
                ..Recorder::default()
            },
        );

        run(&mut pane, &mut host, &keys("x"), 0.0);
        assert_eq!(
            pane.footer(),
            &Footer::Note {
                message: "bound".to_owned()
            }
        );
        assert_eq!(host.calls, ["binding x"]);

        pane.show(Footer::Busy {
            id: "w1".to_owned(),
            verb: None,
        });
        host.calls.clear();
        run(&mut pane, &mut host, &keys("x"), 0.0);
        assert!(
            !host.calls.contains(&"binding x".to_owned()),
            "a busy footer keeps the key from a binding"
        );

        pane.show(Footer::Prompt {
            prompt: Prompt {
                binding: Some("x".to_owned()),
                ..Prompt::default()
            },
        });
        run(&mut pane, &mut host, &keys("a b"), 0.0);
        assert_eq!(host.calls.last().map(String::as_str), Some("binding feed"));
    }
}
