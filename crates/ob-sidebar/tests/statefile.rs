//! The state file as a pane reads it, against the TypeScript (`tests/golden/statefile.json`, frozen: the TypeScript that recorded it is gone).

#[cfg(test)]
mod cases {
    use ob_sidebar::{FileText, try_read_state};
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    #[test]
    fn a_state_file_reads_as_the_typescript_does() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/statefile.json")).expect("golden json");

        for case in golden["cases"].as_array().expect("cases") {
            let file = case["text"]
                .as_str()
                .map_or(FileText::Missing, |text| FileText::Text(text.to_owned()));
            let read = try_read_state(&file);
            let count = read.state["workspaces"]
                .as_object()
                .map_or(0, serde_json::Map::len);

            assert_eq!(
                (
                    read.fault.map_or(Value::Null, Value::from),
                    Value::from(count)
                ),
                (case["fault"].clone(), case["workspaces"].clone()),
                "for {case}"
            );
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_or_parsed_falls_back_with_a_reason() {
        let unreadable = try_read_state(&FileText::Unreadable("EACCES".to_owned()));
        let broken = try_read_state(&FileText::Text("{".to_owned()));

        assert_eq!(unreadable.fault.as_deref(), Some("state.json: EACCES"));
        assert_eq!(
            broken
                .fault
                .is_some_and(|why| why.starts_with("state.json: ")),
            true
        );
        assert_eq!(
            broken.state["workspaces"]
                .as_object()
                .map(serde_json::Map::len),
            Some(0)
        );
    }
}
