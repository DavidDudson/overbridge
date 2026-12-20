//! The last tool calls of an agent, read from its history.

#[cfg(test)]
mod cases {
    use std::fs;

    use ob_sidebar::ToolCall;
    use ob_sidebar_run::{ToolCallCache, parse_tool_calls, recent_tool_calls};
    use pretty_assertions::assert_eq;

    fn call(label: &str, at: f64) -> ToolCall {
        ToolCall {
            label: label.to_owned(),
            at,
        }
    }

    fn pre(tool: &str, at: u32) -> String {
        format!(r#"{{"kind":"claude","event":"PreToolUse","tool":"{tool}","at":{at}}}"#)
    }

    #[test]
    fn the_newest_pre_tool_records_come_first() {
        let text = [
            pre("Read", 1),
            pre("Edit", 2),
            pre("Grep", 3),
            pre("Bash", 4),
        ]
        .join("\n");

        assert_eq!(
            parse_tool_calls(&text, 3),
            vec![call("Bash", 4.0), call("Grep", 3.0), call("Edit", 2.0)]
        );
        assert_eq!(parse_tool_calls(&text, 0), Vec::<ToolCall>::new());
    }

    #[test]
    fn only_a_whole_agent_tool_record_is_a_call() {
        let lines = [
            r#"{"kind":"claude","event":"PostToolUse","tool":"Read","at":1}"#,
            r#"{"kind":"check","event":"PreToolUse","tool":"Read","at":2}"#,
            r#"{"kind":"claude","event":"PreToolUse","at":3}"#,
            r#"{"kind":"claude","event":"PreToolUse","tool":"","at":4}"#,
            r#"{"kind":"claude","event":"PreToolUse","tool":"Read"}"#,
            r#"{"kind":"claude","event":"PreToolUse","tool":"Read","at":"5"}"#,
            "[1,2]",
            "",
            r#"{"kind":"claude","event":"PreToolUse","tool":"Glo"#,
        ]
        .join("\n");

        assert_eq!(parse_tool_calls(&lines, 3), Vec::<ToolCall>::new());
    }

    #[test]
    fn a_label_carries_its_class_and_no_control_characters() {
        let cases = [
            (r#""tool":"Bash","cls":"git""#, "Bash:git"),
            (r#""tool":"Bash","cls":"other""#, "Bash"),
            (r#""tool":"Bash","cls":"""#, "Bash"),
            (r#""tool":"Bash","cls":7"#, "Bash"),
            (r#""tool":"mcp\u001b[31m__x\u0085y""#, "mcp[31m__xy"),
        ];

        for (fields, expected) in cases {
            let line = format!(r#"{{"kind":"claude","event":"PreToolUse",{fields},"at":9}}"#);

            assert_eq!(parse_tool_calls(&line, 1), vec![call(expected, 9.0)]);
        }
    }

    #[test]
    fn a_missing_file_is_no_calls_and_an_unreadable_one_is_none() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;

        assert_eq!(
            recent_tool_calls(&dir.path().join("none.jsonl"), 3),
            Some(Vec::new())
        );
        assert_eq!(recent_tool_calls(dir.path(), 3), None);

        Ok(())
    }

    #[test]
    fn a_file_is_read_from_its_end_and_its_cut_first_line_is_dropped() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("w.jsonl");
        let filler = format!(
            r#"{{"kind":"hook","at":1,"note":"{}"}}"#,
            "x".repeat(40_000)
        );
        let text = format!(
            "{}\n{filler}\n{}\n{}\n",
            pre("Old", 1),
            pre("Edit", 2),
            pre("Read", 3)
        );

        fs::write(&file, text)?;
        assert_eq!(
            recent_tool_calls(&file, 3),
            Some(vec![call("Read", 3.0), call("Edit", 2.0)])
        );

        fs::write(&file, format!("{}\n{}", pre("Old", 1), pre("New", 2)))?;
        assert_eq!(
            recent_tool_calls(&file, 3),
            Some(vec![call("New", 2.0), call("Old", 1.0)])
        );

        Ok(())
    }

    #[test]
    fn an_unchanged_file_is_not_read_again_and_a_changed_one_is() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("w.jsonl");
        let mut cache = ToolCallCache::default();

        assert_eq!(cache.recent(&file, 3), Some(Vec::new()));
        fs::write(&file, format!("{}\n", pre("Read", 1)))?;

        let stamped = fs::metadata(&file)?.modified()?;

        assert_eq!(cache.recent(&file, 3), Some(vec![call("Read", 1.0)]));

        // same size, same time: only a cache can still say Read
        fs::write(&file, format!("{}\n", pre("Edit", 1)))?;
        fs::File::options()
            .write(true)
            .open(&file)?
            .set_modified(stamped)?;
        assert_eq!(cache.recent(&file, 3), Some(vec![call("Read", 1.0)]));

        fs::write(&file, format!("{}\n{}\n", pre("Edit", 1), pre("Bash", 2)))?;
        assert_eq!(
            cache.recent(&file, 3),
            Some(vec![call("Bash", 2.0), call("Edit", 1.0)])
        );

        Ok(())
    }
}
