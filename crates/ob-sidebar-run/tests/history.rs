//! The tab history against what the TypeScript did (`tests/golden/history.json`, made by `tests/golden/record-history.ts`), and its file.

#[cfg(test)]
mod cases {
    use std::collections::HashSet;

    use ob_sidebar::Travel;
    use ob_sidebar_run::{History, move_with_history, read_history, travel, visit};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("golden/history.json")).expect("golden json")
    }

    fn history(value: &Value) -> History {
        serde_json::from_value(value.clone()).expect("history")
    }

    #[test]
    fn visits_match() {
        for case in golden()["visits"].as_array().expect("visits") {
            let out = visit(
                &history(&case["history"]),
                case["leaving"].as_str().expect("leaving"),
            );

            assert_eq!(json!(out), case["out"], "visit of {case}");
        }
    }

    #[test]
    fn travels_match() {
        for case in golden()["travels"].as_array().expect("travels") {
            let way = if case["way"] == "back" {
                Travel::Back
            } else {
                Travel::Forward
            };
            let open: HashSet<String> = serde_json::from_value(case["open"].clone()).expect("open");
            let moved = travel(
                &history(&case["history"]),
                way,
                case["here"].as_str().expect("here"),
                &open,
            );
            let out = json!({ "history": moved.history, "target": moved.target });

            assert_eq!(out, case["out"], "travel of {case}");
        }
    }

    #[test]
    fn a_move_saves_first_and_a_failed_one_puts_the_old_history_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let before = History {
            back: vec!["a".to_owned()],
            forward: Vec::new(),
        };
        let after = visit(&before, "b");

        assert_eq!(read_history(dir.path(), "my session"), History::default());
        assert!(move_with_history(
            dir.path(),
            "my session",
            &before,
            &after,
            || read_history(dir.path(), "my session") == after
        ));
        assert_eq!(read_history(dir.path(), "my session"), after);
        assert!(!move_with_history(
            dir.path(),
            "my session",
            &after,
            &visit(&after, "c"),
            || false
        ));
        assert_eq!(read_history(dir.path(), "my session"), after);
    }
}
