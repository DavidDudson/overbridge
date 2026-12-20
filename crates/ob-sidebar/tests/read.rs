//! The pane's readers against what the TypeScript did (`tests/golden/read.json`, made by `tests/golden/record-read.ts`).

#[cfg(test)]
mod cases {
    use std::collections::HashSet;

    use ob_sidebar::{
        Finish, FinishFacts, Finished, Finisher, Limit, Limits, finish_of, parse_limits,
        recently_finished,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/read.json")).expect("golden json")
    }

    fn facts_of(value: &Value) -> Option<FinishFacts> {
        let flag = |key: &str| value[key].as_bool().expect("flag");

        (!value.is_null()).then(|| FinishFacts {
            clean: flag("clean"),
            landed: flag("prsOpen") || flag("merged"),
            ahead: flag("ahead"),
            open_proposals: u32::try_from(value["openProposals"].as_u64().expect("proposals"))
                .expect("proposals"),
        })
    }

    fn word(finish: Finish) -> &'static str {
        if finish == Finish::Stalled {
            "stalled"
        } else {
            "finished"
        }
    }

    fn num(value: f64) -> Value {
        serde_json::from_str(&value.to_string()).expect("number")
    }

    fn limit_json(limit: Option<Limit>) -> Value {
        limit.map_or(
            Value::Null,
            |limit| json!({ "pct": num(limit.pct), "resetsAt": num(limit.resets_at) }),
        )
    }

    fn limits_json(limits: Option<Limits>) -> Value {
        let Some(Limits {
            at,
            five_hour,
            weekly,
        }) = limits
        else {
            return Value::Null;
        };
        let mut out = json!({ "at": num(at) });

        if five_hour.is_some() {
            out["fiveHour"] = limit_json(five_hour);
        }

        if weekly.is_some() {
            out["weekly"] = limit_json(weekly);
        }

        out
    }

    #[test]
    fn finish_verdicts_match() {
        for case in golden()["finishOfCases"].as_array().expect("cases") {
            let facts = facts_of(&case["facts"]).expect("facts");

            assert_eq!(
                json!(word(finish_of(&facts))),
                case["out"],
                "finish of {case}"
            );
        }
    }

    fn judged(finisher: &mut Finisher, step: &Value) -> Value {
        let stopped: Vec<String> =
            serde_json::from_value(step["stopped"].clone()).expect("stopped");
        let facts = &step["facts"];
        let verdicts = finisher.judge(&stopped, step["nowMs"].as_f64().expect("now"), |ws| {
            facts_of(&facts[ws])
        });

        Value::Object(
            verdicts
                .iter()
                .map(|(ws, finish)| (ws.clone(), json!(word(*finish))))
                .collect(),
        )
    }

    #[test]
    fn the_finisher_memoises_and_prunes() {
        for case in golden()["finisher"].as_array().expect("finisher") {
            let mut finisher = Finisher::default();

            for (step, wanted) in case["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .zip(case["outs"].as_array().expect("outs"))
            {
                assert_eq!(judged(&mut finisher, step), *wanted, "finisher of {case}");
            }
        }
    }

    #[test]
    fn recently_finished_lists_gone_workspaces_once() {
        for case in golden()["finished"].as_array().expect("finished") {
            let log: Vec<Finished> = serde_json::from_value(case["log"].clone()).expect("log");
            let live: HashSet<String> = serde_json::from_value(case["live"].clone()).expect("live");
            let got: Vec<Value> = recently_finished(&log, &live)
                .iter()
                .map(|record| json!({ "ws": record.ws, "atMs": num(record.at_ms) }))
                .collect();
            let wanted: Vec<Value> = case["out"]
                .as_array()
                .expect("out")
                .iter()
                .map(|record| json!({ "ws": record["ws"], "atMs": record["atMs"] }))
                .collect();

            assert_eq!(got, wanted, "finished of {case}");
        }
    }

    #[test]
    fn limits_files_parse_like_the_pane_did() {
        for case in golden()["limits"].as_array().expect("limits") {
            let got = limits_json(parse_limits(case["text"].as_str().expect("text")));

            assert_eq!(got, case["out"], "limits of {case}");
        }
    }
}
