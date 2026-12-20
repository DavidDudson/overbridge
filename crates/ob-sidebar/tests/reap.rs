//! The session-end reaper against what the TypeScript did (`tests/golden/reap.json`, recorded from the TypeScript reaper before it was deleted).

#[cfg(test)]
mod cases {
    use std::cell::RefCell;

    use ob_sidebar::{HostError, ReapCandidate, ReapHost, Reaper};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    struct Scripted<'a> {
        step: &'a Value,
        calls: RefCell<Vec<String>>,
        removed: RefCell<Vec<String>>,
    }

    impl Scripted<'_> {
        fn read(&self, table: &str, what: &str, ws: &str) -> Result<Value, HostError> {
            self.calls.borrow_mut().push(format!("{what}:{ws}"));
            let value = &self.step[table][ws];

            if value.is_null() || value == "throw" {
                return Err(HostError(format!("{what} failed for {ws}")));
            }

            Ok(value.clone())
        }
    }

    impl ReapHost for Scripted<'_> {
        fn ended_for_good(&self, ws: &str) -> Result<bool, HostError> {
            self.read("ended", "ended", ws)
                .map(|value| value.as_bool().expect("flag"))
        }

        fn git_clean(&self, ws: &str) -> Result<bool, HostError> {
            self.read("clean", "clean", ws)
                .map(|value| value.as_bool().expect("flag"))
        }

        fn open_proposals(&self, ws: &str) -> Result<u32, HostError> {
            self.read("proposals", "proposals", ws)
                .map(|value| u32::try_from(value.as_u64().expect("count")).expect("count"))
        }

        fn remove(&self, ws: &str) -> Result<(), HostError> {
            self.calls.borrow_mut().push(format!("remove:{ws}"));

            if self.step["removal"][ws] == "throw" {
                return Err(HostError(format!("remove failed for {ws}")));
            }

            self.removed.borrow_mut().push(ws.to_owned());
            Ok(())
        }
    }

    fn candidate(value: &Value) -> ReapCandidate {
        ReapCandidate {
            tab: value["tab"].as_str().expect("tab").to_owned(),
            error: value["error"].as_str().map(str::to_owned),
            fault: value["fault"].as_str().map(str::to_owned),
            admin: value["admin"].as_bool().unwrap_or(false),
            orchestration: value["orchestration"].as_bool().expect("orchestration"),
        }
    }

    #[test]
    fn the_reaper_removes_flags_and_remembers() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/reap.json")).expect("golden json");

        for case in golden["scenarios"].as_array().expect("scenarios") {
            let mut reaper = Reaper::default();

            for (step, wanted) in case["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .zip(case["outs"].as_array().expect("outs"))
            {
                let host = Scripted {
                    step,
                    calls: RefCell::default(),
                    removed: RefCell::default(),
                };
                let candidates: Vec<ReapCandidate> = step["candidates"]
                    .as_array()
                    .expect("candidates")
                    .iter()
                    .map(candidate)
                    .collect();
                let outcome = reaper.reap(&host, &candidates, step["nowMs"].as_f64().expect("now"));
                let got = json!({
                    "unsaved": outcome.unsaved,
                    "faults": outcome.faults,
                    "removed": *host.removed.borrow(),
                    "calls": *host.calls.borrow(),
                });

                assert_eq!(got, *wanted, "reap of {case}");
            }
        }
    }
}
