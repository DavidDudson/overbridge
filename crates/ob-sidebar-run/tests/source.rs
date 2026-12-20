//! The poll's reads of the state file, the tab order and the finished log.

mod common;

#[cfg(test)]
mod cases {
    use std::collections::HashSet;

    use ob_sidebar::{
        Entry, EntrySource, HostError, OrchestrationTab, Record, Section, Source as _,
    };
    use ob_sidebar_run::{SourceReach, StateSource};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::common::Fake;

    struct Cards;

    impl EntrySource for Cards {
        fn orchestration(&self, tab: &OrchestrationTab) -> Result<Entry, HostError> {
            Ok(Entry {
                tab: tab.tab.clone(),
                section: Section::Orchestration,
                ..Entry::default()
            })
        }

        fn workspace(&self, ws: &str, section: Section) -> Result<Entry, HostError> {
            Ok(Entry {
                tab: ws.to_owned(),
                section,
                ..Entry::default()
            })
        }
    }

    fn reach() -> SourceReach<'static> {
        SourceReach {
            queue: Box::new(|| Ok(None)),
            records: Box::new(|state| {
                state["workspaces"].as_object().map_or_default(|all| {
                    all.keys()
                        .map(|ws| Record {
                            ws: ws.clone(),
                            hidden: ws == "gone",
                            review: false,
                            local_review: false,
                        })
                        .collect()
                })
            }),
            watched: Box::new(|_state| HashSet::new()),
        }
    }

    fn source(file: std::path::PathBuf, mux: &Fake) -> StateSource<'_, Cards> {
        StateSource::new(
            file,
            mux,
            vec![OrchestrationTab {
                tab: "@orch".to_owned(),
                label: "Orchestrator".to_owned(),
                pane: false,
            }],
            Cards,
            reach(),
        )
    }

    #[test]
    fn a_missing_state_file_is_empty_and_a_bad_one_says_why() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("state.json");
        let mux = Fake::new();
        let mut read = source(file.clone(), &mux);
        let last = json!({});

        assert_eq!(read.read_state(&last).expect("read").fault, None);
        std::fs::write(&file, "[1]").expect("write");
        assert_eq!(
            read.read_state(&last).expect("read").fault,
            Some("state.json: expected a mapping, got an array".to_owned())
        );
    }

    #[test]
    fn the_list_follows_the_tab_order_and_leaves_out_hidden_workspaces() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut mux = Fake::new();

        mux.order = vec!["b".to_owned(), "a".to_owned()];

        let mut read = source(dir.path().join("state.json"), &mux);
        let state = json!({ "workspaces": { "a": {}, "b": {}, "gone": {} } });
        let order = read.tab_order().expect("order");
        let tabs: Vec<String> = read
            .entries(&order, &state, None)
            .expect("entries")
            .into_iter()
            .map(|each| each.tab)
            .collect();

        assert_eq!(tabs, ["@orch", "b", "a"]);
    }

    #[test]
    fn the_finished_log_lists_removals_that_are_still_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mux = Fake::new();
        let mut read = source(dir.path().join("state.json"), &mux);
        let state = json!({ "workspaces": { "live": {} }, "cleanups": [
            { "ws": "old", "label": "old", "atMs": 1.0, "outcome": "removed", "cause": "merged" },
            { "ws": "live", "label": "live", "atMs": 2.0, "outcome": "removed", "cause": "merged" },
            { "ws": "bad", "label": "bad", "atMs": 3.0, "outcome": "failed", "cause": "kill" }
        ] });
        let done: Vec<String> = read
            .finished_log(&state)
            .expect("log")
            .into_iter()
            .map(|each| each.ws)
            .collect();

        assert_eq!(done, ["old"]);
    }
}
