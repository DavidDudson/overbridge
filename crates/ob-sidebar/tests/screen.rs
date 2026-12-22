//! One draw of the pane against what the TypeScript painted (`tests/golden/screen.json`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        ActionHost, BindingHost, CardView, Entry, Faults, Footer, HelpGroup, Hours, Input,
        ListLayout, Paint, Pane, Scene, Screen, TabHost, Travel, ViewHost,
    };
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    /// A host that does nothing: the draw only needs the help panel opened.
    struct Idle;

    impl TabHost for Idle {
        fn visit(&mut self, _tab: &str) {}
        fn click(&mut self, _tab: &str) {}
        fn travel(&mut self, _way: Travel, _list: &[Entry]) {}
        fn go_next(&mut self) {}
        fn is_orchestration(&self, _tab: &str) -> bool {
            false
        }
    }

    impl ActionHost for Idle {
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

    impl ViewHost for Idle {
        fn toggle_layout(&mut self) {}
        fn cycle_sort(&mut self) {}
        fn cycle_group(&mut self) {}
        fn toggle_focus(&mut self) {}
        fn toggle_fold(&mut self, _group: &str) {}
        fn reload_bindings(&mut self) {}
    }

    impl BindingHost for Idle {
        fn run_start(&mut self, _repo: &str, _id: &str) {}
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

    fn count(value: &Value) -> usize {
        usize::try_from(value.as_u64().expect("count")).expect("count")
    }

    #[test]
    fn draws_match_across_a_session_of_resizes() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/screen.json")).expect("golden json");
        let groups: Vec<HelpGroup> =
            serde_json::from_value(golden["groups"].clone()).expect("groups");

        for session in golden["sessions"].as_array().expect("sessions") {
            let list: Vec<Entry> = serde_json::from_value(session["list"].clone()).expect("list");
            let own = session["own"].as_str().expect("own");
            let heights = vec![1; list.len()];
            let scene = Scene {
                list: &list,
                own,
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
            let (mut pane, mut screen) = (Pane::default(), Screen::default());

            if session["helpOpen"].as_bool().expect("open") {
                pane.on_chunk(
                    &[Input::Key {
                        key: "?".to_owned(),
                    }],
                    &scene,
                    &mut Idle,
                );
            }

            for draw in session["draws"].as_array().expect("draws") {
                let footer: Footer =
                    serde_json::from_value(draw["footer"].clone()).expect("footer");
                let view = CardView {
                    now: 1_800_000_000_000.0,
                    ..CardView::default()
                };
                let paint = Paint {
                    list: &list,
                    own,
                    height: count(&draw["height"]),
                    width: count(&draw["width"]),
                    now_ms: 1_800_000_000_000.0,
                    limits: None,
                    hours: Hours {
                        working: None,
                        offset_min: 300.0,
                    },
                    finished: &[],
                    version: "v1",
                    view: &view,
                    sort: None,
                    grouping: None,
                    hidden: None,
                    faults: Faults {
                        input: draw["inputFault"].as_str(),
                        poll: draw["pollFault"].as_str(),
                    },
                    help: &groups,
                };

                pane.show(footer);

                let rows = screen.paint(&mut pane, &paint);

                assert_eq!(
                    serde_json::to_value(&rows).expect("rows"),
                    draw["rows"],
                    "draw of {draw}"
                );
            }
        }
    }
}
