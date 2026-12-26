//! The cards of one root: a workspace's card from its record, files and cache, and an orchestration tab's.

#[cfg(test)]
mod cases {
    use ob_proto::agent::AgentState;
    use ob_sidebar::{EntrySource as _, OrchestrationTab, Receipt, Section};
    use ob_sidebar_run::{AgentCards, CardFactsInputs, CardFactsReader, RootCards};

    fn held(meta: std::path::PathBuf) -> impl Fn(&str) -> Option<Value> {
        move |ws| {
            let text = std::fs::read_to_string(meta.join(format!("top/{ws}.json"))).ok()?;

            serde_json::from_str(&text).ok()
        }
    }
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    const NOW: f64 = 1_000_000_000_000.0;

    fn put(dir: &tempfile::TempDir, rel: &str, body: &Value) {
        let file = dir.path().join(rel);

        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, body.to_string()).expect("write");
    }

    fn cards(dir: &tempfile::TempDir) -> RootCards<'static> {
        let meta = dir.path().join("meta");
        let agent = AgentCards::new(meta.clone(), Box::new(|| NOW), Box::new(|_| false));
        let facts = CardFactsReader::new(
            meta,
            dir.path().join("root"),
            CardFactsInputs {
                now_ms: Box::new(|| NOW),
                head_time: Box::new(|_| None),
                idle_days: Box::new(|_| None),
                machine: Box::new(|| None),
                top: Box::new(held(dir.path().join("meta"))),
            },
        );

        RootCards::new(agent, facts, Box::new(|_, _| None))
    }

    #[test]
    fn a_workspace_card_joins_its_record_cache_and_agent_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = cards(&dir);

        put(
            &dir,
            "meta/agent/w.json",
            &json!({ "state": "idle", "at": NOW }),
        );
        put(
            &dir,
            "meta/top/w.json",
            &json!({ "title": "feat: add x", "links": [], "at": NOW }),
        );
        source.begin(
            &json!({ "workspaces": { "w": { "repos": {}, "removeError": "boom" } } }),
            None,
        );

        let entry = source.workspace("w", Section::Workspaces).expect("card");

        assert_eq!(
            (entry.state, entry.label.as_str(), entry.error.as_deref()),
            (Some(AgentState::Idle), "add x", Some("boom"))
        );
    }

    #[test]
    fn a_malformed_record_is_a_fault_card() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = cards(&dir);

        source.begin(&json!({ "workspaces": { "w": 5 } }), None);

        assert_eq!(
            source
                .workspace("w", Section::Workspaces)
                .expect("card")
                .fault
                .as_deref(),
            Some("state record is a number, not a mapping")
        );
    }

    #[test]
    fn the_orchestrator_card_carries_the_last_turn_unless_it_has_a_pane() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = cards(&dir);
        let tab = |pane| OrchestrationTab {
            tab: "@orch".to_owned(),
            label: "Orchestrator".to_owned(),
            pane,
        };

        put(
            &dir,
            "meta/agent/@orch.json",
            &json!({ "state": "idle", "at": NOW }),
        );
        put(
            &dir,
            "meta/agent/@orch.turn.json",
            &json!({ "startedAt": 0.0, "endedAt": 60_000.0 }),
        );

        assert_eq!(
            source.orchestration(&tab(false)).expect("card").receipt,
            Some(Receipt {
                ms: 60_000.0,
                edits: 0,
                errors: 0
            })
        );
        assert_eq!(
            source.orchestration(&tab(true)).expect("card").receipt,
            None
        );
    }
}
