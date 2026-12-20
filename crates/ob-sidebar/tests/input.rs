//! Input steps, prompt plans and help keys against what the TypeScript did (`tests/golden/input.json`, made by `tests/golden/record-input.ts`).

#[cfg(test)]
mod cases {
    use ob_sidebar::{
        Entry, HelpStep, Input, KillStep, ListLayout, Prompt, Section, StartPlan, Step, Travel,
        commit_digit, entry_at, help_key_step, hits_help_hint, kill_step, parse_start, step_for,
        target_for,
    };
    use pretty_assertions::assert_eq;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/input.json")).expect("golden json")
    }

    fn parse<T: DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).expect("typed")
    }

    fn count(value: &Value) -> usize {
        usize::try_from(value.as_u64().expect("count")).expect("count")
    }

    fn number(value: f64) -> Value {
        serde_json::from_str(&value.to_string()).expect("number")
    }

    fn optional(index: Option<usize>) -> Value {
        index.map_or(Value::Null, |index| json!(index))
    }

    fn step_json(step: &Step) -> Value {
        let mut out = serde_json::Map::new();

        if let Some(index) = step.clicked {
            out.insert("clicked".to_owned(), json!(index));
        }

        if let Some(index) = step.target {
            out.insert("target".to_owned(), json!(index));
        }

        if let Some(way) = step.travel {
            out.insert(
                "travel".to_owned(),
                json!(if way == Travel::Back {
                    "back"
                } else {
                    "forward"
                }),
            );
        }

        out.insert("pending".to_owned(), json!(step.pending));

        Value::Object(out)
    }

    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), sorted(item)))
                    .collect(),
            ),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => value.clone(),
        }
    }

    #[test]
    fn steps_and_targets_match() {
        for case in golden()["layouts"].as_array().expect("layouts") {
            let heights: Vec<usize> = parse(&case["layout"]["heights"]);
            let layout = ListLayout {
                offset: count(&case["layout"]["offset"]),
                heights: &heights,
                rows: count(&case["layout"]["rows"]),
                pinned: count(&case["layout"]["pinned"]),
            };
            let input: Input = parse(&case["input"]);
            let current = case["current"].as_i64().expect("current");
            let pending = case["pending"].as_str().expect("pending");

            assert_eq!(
                optional(target_for(&input, current, &layout)),
                case["target"],
                "target of {case}"
            );
            assert_eq!(
                sorted(&step_json(&step_for(&input, current, &layout, pending))),
                sorted(&case["step"]),
                "step of {case}"
            );
        }
    }

    #[test]
    fn rows_map_to_entries() {
        for case in golden()["entryAts"].as_array().expect("entryAts") {
            let heights: Vec<usize> = parse(&case["heights"]);
            let hit = entry_at(
                count(&case["row"]),
                count(&case["offset"]),
                &heights,
                count(&case["rows"]),
                count(&case["top"]),
            );

            assert_eq!(optional(hit), case["out"], "entry at of {case}");
        }
    }

    #[test]
    fn held_digits_commit_to_their_tab() {
        for case in golden()["digits"].as_array().expect("digits") {
            let list: Vec<Entry> = case["tabs"]
                .as_array()
                .expect("tabs")
                .iter()
                .map(|tab| Entry {
                    tab: tab["tab"].as_str().expect("tab").to_owned(),
                    section: if tab["section"] == "orchestration" {
                        Section::Orchestration
                    } else {
                        Section::Workspaces
                    },
                    ..Entry::default()
                })
                .collect();
            let out = commit_digit(
                case["pending"].as_str().expect("pending"),
                &list,
                case["own"].as_str().expect("own"),
                case["focused"].as_str(),
            );

            assert_eq!(optional(out), case["out"], "commit of {case}");
        }
    }

    #[test]
    fn prompts_and_kills_match() {
        for case in golden()["starts"].as_array().expect("starts") {
            let prompt: Prompt = parse(&case["prompt"]);
            let holds: Vec<String> = parse(&case["holds"]);
            let out = match parse_start(&prompt, &holds) {
                StartPlan::Run { repo, id } => json!({ "kind": "run", "repo": repo, "id": id }),
                StartPlan::AskRepo { id } => json!({ "kind": "ask-repo", "id": id }),
                StartPlan::Invalid { message } => json!({ "kind": "invalid", "message": message }),
            };

            assert_eq!(out, case["out"], "start of {case}");
        }

        for case in golden()["kills"].as_array().expect("kills") {
            let ws = case["ws"].as_str().expect("ws");
            let out = match kill_step(
                ws,
                case["orchestration"].as_bool().expect("orchestration"),
                case["armed"].as_f64(),
                case["now"].as_f64().expect("now"),
            ) {
                KillStep::Refuse { message } => json!({ "kind": "refuse", "message": message }),
                KillStep::Arm {
                    armed_at_ms,
                    message,
                } => json!({ "kind": "arm", "armedAtMs": number(armed_at_ms), "message": message }),
                KillStep::Kill => json!({ "kind": "kill" }),
            };

            assert_eq!(out, case["out"], "kill of {case}");
        }
    }

    #[test]
    fn help_keys_match() {
        for case in golden()["helps"].as_array().expect("helps") {
            let input: Input = parse(&case["input"]);
            let out = match help_key_step(
                case["open"].as_bool().expect("open"),
                &input,
                count(&case["height"]),
            ) {
                HelpStep::Toggle => json!({ "kind": "toggle" }),
                HelpStep::Close => json!({ "kind": "close" }),
                HelpStep::Scroll(delta) => json!({ "kind": "scroll", "delta": delta }),
                HelpStep::Pass => json!({ "kind": "pass" }),
            };

            assert_eq!(out, case["out"], "help key of {case}");
        }

        for case in golden()["hints"].as_array().expect("hints") {
            let hit = hits_help_hint(
                count(&case["col"]),
                count(&case["row"]),
                count(&case["height"]),
            );

            assert_eq!(Value::Bool(hit), case["out"], "hint of {case}");
        }
    }
}
