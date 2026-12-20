//! A card's reads of the hook's files: state, proposals, gauge, receipt and tooling.

#[cfg(test)]
mod cases {
    use ob_proto::agent::AgentState;
    use ob_sidebar::{CardSource as _, Gauge, Receipt, Section};
    use ob_sidebar_run::AgentCards;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    const NOW: f64 = 1_000_000_000_000.0;

    fn put(dir: &tempfile::TempDir, rel: &str, body: &Value) {
        let file = dir.path().join(rel);

        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, body.to_string()).expect("write");
    }

    fn cards(dir: &tempfile::TempDir, now: f64) -> AgentCards<'static> {
        AgentCards::new(
            dir.path().to_path_buf(),
            Box::new(move || now),
            Box::new(|pid| (pid - 7.0).abs() < 0.5),
        )
    }

    #[test]
    fn a_busy_record_gives_a_busy_card_with_its_action() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            &dir,
            "agent/w.json",
            &json!({ "state": "busy", "at": NOW - 1_000.0, "since": NOW - 5_000.0, "action": "Read", "goal": "fixing CI" }),
        );

        let entry = cards(&dir, NOW)
            .entry_for("w", Section::Workspaces, "w")
            .expect("entry");

        assert_eq!(
            (
                entry.state,
                entry.action.as_deref(),
                entry.goal.as_deref(),
                entry.since
            ),
            (
                Some(AgentState::Busy),
                Some("Read"),
                Some("fixing CI"),
                Some(NOW - 5_000.0)
            )
        );
    }

    #[test]
    fn a_stale_or_missing_record_has_no_state_and_a_pending_proposal_waits() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            &dir,
            "agent/old.json",
            &json!({ "state": "busy", "at": NOW - 700_000.0 }),
        );
        assert_eq!(
            cards(&dir, NOW)
                .entry_for("old", Section::Workspaces, "old")
                .expect("entry")
                .state,
            None
        );
        assert_eq!(
            cards(&dir, NOW)
                .entry_for("none", Section::Workspaces, "none")
                .expect("entry")
                .state,
            None
        );

        put(
            &dir,
            "propose/w.json",
            &json!({ "v": 1, "proposals": [{ "id": 1, "dir": "d", "file": "f", "kind": "docs", "why": "y", "diff": "x", "status": "pending", "rev": 1 }] }),
        );

        let waiting = cards(&dir, NOW)
            .entry_for("w", Section::Workspaces, "w")
            .expect("entry");

        assert_eq!(
            (waiting.state, waiting.proposals),
            (Some(AgentState::Waiting), 1)
        );
    }

    #[test]
    fn a_done_record_reads_as_background_while_a_recorded_shell_runs() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            &dir,
            "agent/w.json",
            &json!({ "state": "done", "at": NOW, "bg": [7, 8] }),
        );

        let entry = cards(&dir, NOW)
            .entry_for("w", Section::Workspaces, "w")
            .expect("entry");

        assert_eq!((entry.state, entry.agents), (Some(AgentState::Bg), 1));
    }

    #[test]
    fn the_gauge_needs_a_fresh_context_and_the_receipt_a_finished_turn() {
        let dir = tempfile::tempdir().expect("tempdir");

        put(
            &dir,
            "context/w.json",
            &json!({ "at": NOW - 1_000.0, "pct": 62.4 }),
        );
        put(
            &dir,
            "agent/w.turn.json",
            &json!({ "startedAt": 1_000.0, "endedAt": 134_000.0, "edits": 3, "errors": 1 }),
        );

        assert_eq!(
            cards(&dir, NOW).gauge("w").expect("gauge"),
            Some(Gauge {
                pct: 62,
                compacted: false
            })
        );
        assert_eq!(
            cards(&dir, NOW + 700_000.0).gauge("w").expect("gauge"),
            None
        );
        assert_eq!(
            cards(&dir, NOW).receipt("w"),
            Some(Receipt {
                ms: 133_000.0,
                edits: 3,
                errors: 1
            })
        );
        assert_eq!(cards(&dir, NOW).receipt("other"), None);
    }

    #[test]
    fn a_young_tooling_marker_counts_and_an_old_one_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("agent").join("w.tooling").join("call");

        std::fs::create_dir_all(marker.parent().expect("parent")).expect("dir");
        std::fs::write(&marker, "").expect("write");

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs_f64()
            * 1000.0;

        assert!(cards(&dir, now).tooling("w").expect("tooling"));
        assert!(
            !cards(&dir, now + 3_600_000.0)
                .tooling("w")
                .expect("tooling")
        );
        assert!(!cards(&dir, now).tooling("none").expect("tooling"));
    }
}
