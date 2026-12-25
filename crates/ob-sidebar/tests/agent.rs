//! The agent record and the card built from it, against `tests/golden/agent.json`.

#[cfg(test)]
mod cases {
    use ob_proto::agent::AgentState;
    use ob_sidebar::{
        AgentDetail, AgentWorld, CardInputs, Section, TabBadge, entry_for, glyph_for, group_key,
        parse_agent_detail, state_text,
    };
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn detail_json(found: &AgentDetail) -> Value {
        let mut out = json!({ "state": found.state.as_str(), "agents": found.agents });

        for (key, value) in [
            ("reason", &found.reason),
            ("tool", &found.tool),
            ("goal", &found.goal),
            ("action", &found.action),
        ] {
            if let Some(text) = value {
                out[key] = Value::from(text.as_str());
            }
        }

        for (key, value) in [("since", found.since), ("actionSince", found.action_since)] {
            if let Some(number) = value {
                out[key] = Value::from(number);
            }
        }

        out
    }

    /// The golden with every number read as a float, as the record keeps them.
    fn floats(golden: &Value) -> Value {
        match golden {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), floats(value)))
                    .collect(),
            ),
            Value::Number(number) => number.as_f64().map_or(Value::Null, Value::from),
            Value::Null | Value::Bool(_) | Value::String(_) | Value::Array(_) => golden.clone(),
        }
    }

    #[test]
    fn a_record_reads_as_the_typescript_does() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/agent.json")).expect("golden json");
        let now = golden["now"].as_f64().expect("now");

        for case in golden["cases"].as_array().expect("cases") {
            let world = AgentWorld {
                now,
                subagents: case["fresh"].as_u64().expect("fresh"),
                alive: |pid: f64| pid % 2.0 == 0.0,
            };
            let found = parse_agent_detail(&case["raw"], &world);

            assert_eq!(
                floats(&found.as_ref().map_or(Value::Null, detail_json)),
                floats(&case["detail"]),
                "record {case}"
            );
            assert_eq!(
                glyph_for(found.as_ref().map(|state| &state.state)),
                case["glyph"].as_str().expect("glyph"),
                "glyph {case}"
            );
        }
    }

    fn busy() -> AgentDetail {
        AgentDetail {
            state: AgentState::Busy,
            reason: None,
            since: Some(5.0),
            tool: Some("Bash".to_owned()),
            goal: Some("fixing CI".to_owned()),
            action: Some("Read".to_owned()),
            action_since: Some(9.0),
            agents: 2,
        }
    }

    #[test]
    fn a_busy_agent_on_a_check_call_is_not_burning_tokens() {
        let entry = ob_sidebar::Entry {
            state: Some(AgentState::Busy),
            action: Some("checking:lint".to_owned()),
            ..ob_sidebar::Entry::default()
        };

        assert_eq!(state_text(&entry, 0.0).text, "waiting on checks · lint");
        assert_eq!(group_key(&entry), Some("waiting-on-checks"));
    }

    #[test]
    fn a_pending_proposal_makes_the_card_wait_and_hides_its_tool() {
        let detail = busy();
        let card = entry_for(
            "w",
            Section::Workspaces,
            "label",
            &CardInputs {
                detail: Some(&detail),
                proposals: 3,
                badge: None,
            },
        );

        assert_eq!(
            (card.state, card.proposals, card.tool, card.glyph),
            (Some(AgentState::Waiting), 3, None, "\u{f02d7}".to_owned())
        );
    }

    #[test]
    fn the_detail_fields_are_copied_and_a_badge_counts_in_the_label() {
        let detail = busy();
        let badge = TabBadge {
            count: 5,
            icons: Vec::new(),
            summary: None,
            at: None,
            each_color: false,
        };
        let card = entry_for(
            "@prs",
            Section::Orchestration,
            "reviews",
            &CardInputs {
                detail: Some(&detail),
                proposals: 0,
                badge: Some(&badge),
            },
        );

        assert_eq!(
            (
                card.label.as_str(),
                card.tool.as_deref(),
                card.since,
                card.agents,
                card.goal.as_deref(),
                card.action.as_deref(),
                card.action_since
            ),
            (
                "reviews 5",
                Some("Bash"),
                Some(5.0),
                2,
                Some("fixing CI"),
                Some("Read"),
                Some(9.0)
            )
        );
    }

    #[test]
    fn a_card_with_no_record_has_the_unknown_glyph_and_the_bare_label() {
        let card = entry_for("w", Section::Workspaces, "label", &CardInputs::default());

        assert_eq!(
            (card.state, card.glyph.as_str(), card.label.as_str()),
            (None, "·", "label")
        );
    }
}
