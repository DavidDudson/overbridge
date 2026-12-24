//! What a poll makes of a card against what the TypeScript did (`tests/golden/poll.json`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Checks, Entry, Facts, Finish, Progress, Section, group_key, settle, stopped_tabs,
        with_counts, with_finish, with_waiting_glyph,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/poll.json")).expect("golden json")
    }

    fn entry_of(value: &Value) -> Entry {
        serde_json::from_value(value.clone()).expect("entry")
    }

    fn section_name(section: Section) -> &'static str {
        match section {
            Section::Orchestration => "orchestration",
            Section::Workspaces => "workspaces",
            Section::LocalReview => "local review",
            Section::Reviews => "reviews",
            Section::Watching => "watching",
        }
    }

    fn view(entry: &Entry) -> Value {
        let finish = entry.finish.map_or(Value::Null, |finish| {
            json!(if finish == Finish::Stalled {
                "stalled"
            } else {
                "finished"
            })
        });
        let counts = entry.counts.as_ref().map_or(Value::Null, |counts| {
            json!({ "watching": counts.watching, "needsYou": counts.needs_you, "kinds": counts.kinds })
        });

        json!({ "tab": entry.tab, "section": section_name(entry.section), "glyph": entry.glyph, "finish": finish, "counts": counts })
    }

    #[test]
    fn work_left_is_stuck_only_when_nothing_will_pick_it_up() {
        let stopped = |section: &str| {
            entry_of(&json!({
                "tab": "a", "section": section, "glyph": "g", "label": "a", "state": "done"
            }))
        };
        let with_checks = Entry {
            checks: Some(Checks {
                running: 0,
                waiting: 1,
                heavy_running: 0,
                heavy_waiting: 0,
            }),
            ..stopped("workspaces")
        };
        let table = [
            (stopped("workspaces"), "stuck"),
            (with_checks, "waiting-on-checks"),
            (stopped("local review"), "review-ready"),
        ];

        for (entry, want) in table {
            let judged = with_finish(entry, Some(Finish::Stalled));

            assert_eq!(group_key(&judged), Some(want));
            // only a stuck card takes the stalled glyph
            assert_eq!(judged.glyph == "g", want != "stuck");
        }
    }

    #[test]
    fn finish_and_waiting_glyphs_match() {
        let golden = golden();

        for case in golden["finishes"].as_array().expect("finishes") {
            let finish = match case["finish"].as_str() {
                Some("stalled") => Some(Finish::Stalled),
                Some(_) => Some(Finish::Finished),
                None => None,
            };

            assert_eq!(
                view(&with_finish(entry_of(&case["entry"]), finish)),
                case["out"],
                "finish of {case}"
            );
        }

        for case in golden["waits"].as_array().expect("waits") {
            assert_eq!(
                view(&with_waiting_glyph(entry_of(&case["entry"]))),
                case["out"],
                "wait of {case}"
            );
        }
    }

    #[test]
    fn counts_go_to_the_orchestrator() {
        for case in golden()["counts"].as_array().expect("counts") {
            let list: Vec<Entry> = case["list"]
                .as_array()
                .expect("list")
                .iter()
                .map(entry_of)
                .collect();
            let orchestrators: Vec<&str> = case["orchestrators"]
                .as_array()
                .expect("orchestrators")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let out: Vec<Value> = with_counts(&list, |tab| orchestrators.contains(&tab))
                .iter()
                .map(view)
                .collect();

            assert_eq!(Value::Array(out), case["out"], "counts of {case}");
        }
    }

    #[test]
    fn settling_a_card_builds_its_task_text() {
        let raw = Entry {
            tab: "a".to_owned(),
            local_note: Some("note".to_owned()),
            ..Entry::default()
        };
        let progress = Progress {
            text: "check fixes".to_owned(),
            ..Progress::default()
        };
        let with_both = settle(
            &raw,
            &Facts {
                progress: Some(&progress),
                ..Facts::default()
            },
        );
        let note_only = settle(&raw, &Facts::default());
        let kept = settle(
            &Entry {
                task: Some(String::new()),
                ..raw.clone()
            },
            &Facts {
                progress: Some(&progress),
                ..Facts::default()
            },
        );
        let faulted = settle(
            &raw,
            &Facts {
                fault: Some("boom"),
                unsaved: true,
                ..Facts::default()
            },
        );
        let unsaved = settle(
            &raw,
            &Facts {
                fault: Some(""),
                unsaved: true,
                ..Facts::default()
            },
        );

        assert_eq!(with_both.task.as_deref(), Some("check fixes · note"));
        assert_eq!(note_only.task.as_deref(), Some("note"));
        assert_eq!(kept.task.as_deref(), Some(""));
        assert_eq!(
            (faulted.fault.as_deref(), faulted.marks.unsaved),
            (Some("boom"), false)
        );
        assert_eq!((unsaved.fault, unsaved.marks.unsaved), (None, true));
    }

    #[test]
    fn stopped_tabs_are_the_finished_workspaces_without_a_fault() {
        let done = |tab: &str, section: Section, fault: Option<&str>| Entry {
            tab: tab.to_owned(),
            section,
            state: Some(ob_proto::agent::AgentState::Done),
            fault: fault.map(str::to_owned),
            ..Entry::default()
        };
        let list = vec![
            done("pinned", Section::Orchestration, None),
            done("ok", Section::Workspaces, None),
            done("bad", Section::Workspaces, Some("x")),
            done("empty-fault", Section::Watching, Some("")),
            Entry {
                tab: "busy".to_owned(),
                ..Entry::default()
            },
        ];

        assert_eq!(stopped_tabs(&list), ["ok", "empty-fault"]);
    }
}
