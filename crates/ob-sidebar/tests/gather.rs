//! One poll against what the TypeScript did with throwing readers (`tests/golden/gather.json`, made by `tests/golden/record-gather.ts`).

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, HashSet};
    use std::rc::Rc;

    use ob_proto::gui::StateCard;
    use ob_sidebar::{
        Decorated, Entry, Extras, Finish, Finished, HostError, Judge, Limits, Model, Progress,
        Readers, Reaped, Section, Source, StateRead, gather, recently_finished,
    };
    use pretty_assertions::assert_eq;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    /// Readers that answer from one golden case and fail where the TypeScript's did.
    struct Fake {
        case: Value,
        calls: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Fake {
        fn step(&self, call: &'static str, key: &str) -> Result<(), HostError> {
            self.calls.borrow_mut().push(call);

            if self.case["plan"][key] == "throws" {
                return Err(HostError(format!("boom {key}")));
            }

            Ok(())
        }

        fn entries_of(&self, key: &str) -> Vec<Entry> {
            typed(&self.case[key])
        }
    }

    impl Source for Fake {
        type State = Value;
        type Queue = ();

        fn read_state(&mut self, _last: &Value) -> Result<StateRead<Value>, HostError> {
            self.step("readState", "state")?;

            Ok(StateRead {
                state: self.case["stateIn"].clone(),
                fault: self.case["stateFault"].as_str().map(str::to_owned),
            })
        }

        fn tab_order(&mut self) -> Result<Vec<String>, HostError> {
            self.step("tabOrder", "tabs")?;

            Ok(vec!["t0".to_owned(), "t1".to_owned()])
        }

        fn queue(&mut self) -> Result<Option<()>, HostError> {
            self.step("queue", "check queue")?;

            Ok(None)
        }

        fn entries(
            &mut self,
            _order: &[String],
            _state: &Value,
            _queue: Option<&()>,
        ) -> Result<Vec<Entry>, HostError> {
            self.step("entries", "workspace list")?;

            Ok(self.entries_of("listed"))
        }

        fn finished_log(&mut self, state: &Value) -> Result<Vec<Finished>, HostError> {
            let log: Vec<Finished> = typed(state.get("cleanups").unwrap_or(&json!([])));
            let live: HashSet<String> = state["workspaces"]
                .as_object()
                .expect("workspaces")
                .keys()
                .cloned()
                .collect();

            Ok(recently_finished(&log, &live))
        }
    }

    impl Judge for Fake {
        fn reap(&mut self, _list: &[Entry]) -> Result<Reaped, HostError> {
            self.step("reap", "auto-remove")?;

            Ok(Reaped {
                unsaved: typed(&self.case["unsaved"]),
                faults: typed(&self.case["reapFaults"]),
            })
        }

        fn finish(&mut self, _stopped: &[String]) -> Result<BTreeMap<String, Finish>, HostError> {
            self.step("finish", "finish")?;

            Ok(typed(&self.case["verdicts"]))
        }

        fn cards(&mut self) -> Result<BTreeMap<String, StateCard>, HostError> {
            self.step("cards", "state cards")?;

            Ok(BTreeMap::new())
        }

        fn progress(&mut self, _tab: &str, _card: &StateCard) -> Option<Progress> {
            None
        }

        fn is_orchestrator(&self, _tab: &str) -> bool {
            true
        }
    }

    impl Extras<Value> for Fake {
        fn decorate(
            &mut self,
            _list: &[Entry],
            _state: &Value,
        ) -> Result<Option<Decorated>, HostError> {
            self.step("decorate", "decorators")?;

            Ok(self.case["decorated"].as_object().map(|found| Decorated {
                list: typed(&found["list"]),
                error: found
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }))
        }

        fn limits(&mut self) -> Result<Option<Limits>, HostError> {
            self.step("limits", "limits")?;

            Ok(typed(&self.case["limits"]))
        }

        fn working_hours(&mut self) -> Result<Option<Value>, HostError> {
            self.step("workingHours", "working hours")?;

            Ok(Some(self.case["hours"].clone()).filter(|hours| !hours.is_null()))
        }

        fn errors(&mut self) -> Result<Option<String>, HostError> {
            self.step("errors", "errors")?;

            Ok(self.case["hint"].as_str().map(str::to_owned))
        }
    }

    fn typed<T: DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).expect("typed")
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

        json!({ "tab": entry.tab, "section": section_name(entry.section), "glyph": entry.glyph, "finish": finish, "counts": counts, "fault": entry.fault, "unsaved": entry.marks.unsaved })
    }

    fn expected(entry: &Value) -> Value {
        json!({
            "tab": entry["tab"], "section": entry["section"], "glyph": entry["glyph"],
            "finish": entry.get("finish").unwrap_or(&Value::Null), "counts": entry.get("counts").unwrap_or(&Value::Null),
            "fault": entry.get("fault").unwrap_or(&Value::Null), "unsaved": entry.get("unsaved").unwrap_or(&json!(false)),
        })
    }

    fn views(entries: &[Entry]) -> Value {
        Value::Array(entries.iter().map(view).collect())
    }

    #[test]
    fn polls_match_with_readers_that_throw() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/gather.json")).expect("golden json");
        let cases = golden["cases"].as_array().expect("cases");

        for case in cases {
            let last = Model {
                list: typed(&case["last"]["list"]),
                limits: None,
                working_hours: None,
                state: json!({ "version": 1, "workspaces": { "w0": {} } }),
                finished: typed(&case["lastFinished"]),
                fault: None,
                faults: Vec::new(),
                error_hint: None,
                decor_error: None,
            };
            let calls = Rc::new(RefCell::new(Vec::new()));
            let readers = || Fake {
                case: case.clone(),
                calls: Rc::clone(&calls),
            };
            let (mut source, mut judge, mut extras) = (readers(), readers(), readers());
            let model = gather(
                &mut Readers {
                    source: &mut source,
                    judge: &mut judge,
                    extras: &mut extras,
                },
                &last,
            );
            let wanted: Vec<Value> = case["model"]["list"]
                .as_array()
                .expect("model list")
                .iter()
                .map(expected)
                .collect();

            assert_eq!(views(&model.list), Value::Array(wanted), "list of {case}");
            assert_eq!(json!(*calls.borrow()), case["calls"], "calls of {case}");
            assert_eq!(
                model.fault.as_deref(),
                case["model"]["fault"].as_str(),
                "fault of {case}"
            );
            assert_eq!(
                model.decor_error.as_deref(),
                case["model"]["decorError"].as_str(),
                "decor error of {case}"
            );
            assert_eq!(
                model.error_hint.as_deref(),
                case["model"]["errorHint"].as_str(),
                "hint of {case}"
            );
            assert_eq!(
                model.finished.len(),
                case["model"]["finished"]
                    .as_array()
                    .expect("finished")
                    .len(),
                "finished of {case}"
            );
            assert_eq!(model.state, case["model"]["state"], "state of {case}");
        }
    }
}
