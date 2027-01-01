//! What a `REPL` call did, from the calls made inside it.

use std::collections::BTreeSet;

use crate::transcript::{Block, Tool};

const EDITS: [&str; 3] = ["Edit", "Write", "MultiEdit"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub commands: usize,
    /// Distinct files.
    pub read: usize,
    /// Distinct files.
    pub edited: usize,
    /// Calls that are none of the above.
    pub others: usize,
    pub failed: usize,
    pub added: u32,
    pub removed: u32,
}

impl Summary {
    /// The counts that are not zero; line counts are drawn apart.
    #[must_use]
    pub fn words(&self) -> String {
        let plural = |count: usize, one: &str| {
            let tail = if count == 1 { "" } else { "s" };

            (count > 0).then(|| format!("{count} {one}{tail}"))
        };
        let with = |verb: &str, count: usize| (count > 0).then(|| format!("{verb} {count}"));

        [
            plural(self.commands, "command"),
            with("read", self.read),
            with("edited", self.edited),
            plural(self.others, "other call"),
            (self.failed > 0).then(|| format!("{} failed", self.failed)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
    }
}

fn calls(tool: &Tool) -> impl Iterator<Item = &Tool> {
    tool.children.iter().filter_map(|block| match block {
        Block::Tool(child) => Some(child.as_ref()),
        Block::User { .. }
        | Block::Assistant { .. }
        | Block::Thinking { .. }
        | Block::Error { .. }
        | Block::Note { .. } => None,
    })
}

#[must_use]
pub fn summary(tool: &Tool) -> Summary {
    let files = |names: &[&str]| {
        calls(tool)
            .filter(|call| names.contains(&call.name.as_str()) && !call.failed)
            .map(|call| call.input.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    };
    let (added, removed) = calls(tool)
        .filter_map(|call| call.changed)
        .fold((0_u32, 0_u32), |(added, removed), (more, less)| {
            (added.saturating_add(more), removed.saturating_add(less))
        });

    Summary {
        commands: calls(tool).filter(|call| call.name == "Bash").count(),
        read: files(&["Read"]),
        edited: files(&EDITS),
        others: calls(tool)
            .filter(|call| {
                !["Bash", "Read"].contains(&call.name.as_str())
                    && !EDITS.contains(&call.name.as_str())
            })
            .count(),
        failed: calls(tool).filter(|call| call.failed).count(),
        added,
        removed,
    }
}

/// The first line saying why: of the first failed call inside, else of the failed call itself.
#[must_use]
pub fn first_error(tool: &Tool) -> Option<&str> {
    let failed = calls(tool)
        .find(|call| call.failed)
        .or_else(|| tool.failed.then_some(tool))?;

    error_line(failed)
}

/// The line of a call's own output that says why it failed; none while it has not.
#[must_use]
pub fn own_error(tool: &Tool) -> Option<&str> {
    tool.failed.then_some(tool).and_then(error_line)
}

fn error_line(failed: &Tool) -> Option<&str> {
    let lines = || {
        failed
            .output
            .iter()
            .flat_map(|output| output.lines())
            .filter(|line| !line.trim().is_empty())
    };

    lines()
        .find(|line| !line.starts_with("Exit code "))
        .or_else(|| lines().next())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::transcript::Transcript;
    use ob_chat::claude_events;

    fn tool(name: &str, input: &str, output: &str, failed: bool) -> Tool {
        Tool {
            id: input.to_owned(),
            name: name.to_owned(),
            input: input.to_owned(),
            reason: "".into(),
            line: None,
            output: Some(output.to_owned()),
            failed,
            script: None,
            changed: None,
            millis: None,
            children: Vec::new(),
        }
    }

    fn repl(children: Vec<Tool>) -> Tool {
        Tool {
            children: children
                .into_iter()
                .map(|tool| Block::Tool(Box::new(tool)))
                .collect(),
            ..tool("REPL", "why", "", false)
        }
    }

    #[test]
    fn the_summary_counts_commands_files_line_changes_and_failures() {
        let edit = |file: &str, changed| Tool {
            changed: Some(changed),
            ..tool("Edit", file, "", false)
        };
        let ran = repl(vec![
            tool("Bash", "ls", "", false),
            tool("Bash", "cargo test", "boom", true),
            tool("Read", "a.rs", "", false),
            tool("Read", "a.rs", "", false),
            edit("a.rs", (2, 1)),
            edit("a.rs", (10, 2)),
            tool("mcp__x__y", "{}", "", false),
        ]);

        let got = summary(&ran);

        assert_eq!(
            (got.words().as_str(), got.added, got.removed),
            (
                "2 commands \u{b7} read 1 \u{b7} edited 1 \u{b7} 1 other call \u{b7} 1 failed",
                12,
                3
            )
        );
    }

    #[rstest]
    #[case::none(vec![tool("Bash", "ls", "fine", false)], false, None)]
    #[case::inner(vec![tool("Bash", "ls", "Exit code 1\n\nno such file", true)], false, Some("no such file"))]
    #[case::exit_code_only(vec![tool("Bash", "ls", "Exit code 1", true)], false, Some("Exit code 1"))]
    #[case::the_script_itself(vec![], true, Some("TypeError: x"))]
    fn the_first_error_line_is_found(
        #[case] children: Vec<Tool>,
        #[case] failed: bool,
        #[case] want: Option<&str>,
    ) {
        let ran = Tool {
            failed,
            output: Some("TypeError: x\nat line 1".to_owned()),
            ..repl(children)
        };

        assert_eq!(first_error(&ran), want);
    }

    fn line(kind: &str, extra: &str, block: &str) -> String {
        format!(r#"{{"type":"{kind}",{extra}"message":{{"content":[{block}]}}}}"#)
    }

    fn script_call() -> [String; 2] {
        [
            line(
                "assistant",
                "",
                r#"{"type":"tool_use","id":"r","name":"REPL","input":{"code":"await x()","description":"Fix it"}}"#,
            ),
            line(
                "user",
                r#""toolUseResult":{"asyncDispatched":true,"evalId":3},"#,
                r#"{"type":"tool_result","tool_use_id":"r","content":"(dispatched #3)"}"#,
            ),
        ]
    }

    fn read(lines: &[String]) -> Vec<Tool> {
        let mut transcript = Transcript::new();
        for event in claude_events(&lines.join("\n")) {
            transcript.apply(event);
        }

        transcript
            .blocks()
            .iter()
            .filter_map(|block| match block {
                Block::Tool(tool) => Some(tool.as_ref().clone()),
                Block::User { .. }
                | Block::Assistant { .. }
                | Block::Thinking { .. }
                | Block::Error { .. }
                | Block::Note { .. } => None,
            })
            .collect()
    }

    #[test]
    fn a_script_stays_running_after_its_receipt() {
        let got = read(&script_call());

        assert_eq!(
            got.first().map(|row| (
                row.input.as_str(),
                row.script.as_deref(),
                row.output.as_deref()
            )),
            Some(("Fix it", Some("await x()"), None))
        );
    }

    #[test]
    fn a_scripts_end_and_its_inner_edit_go_under_its_call_not_the_poll() {
        let envelope = r#"<event nonce=\"n\" kind=\"repl-eval\" at=\"t\" eval=\"3\" ms=\"1500\" status=\"settled\">\n<error>TypeError: a &lt; b</error>\n</event>"#;
        let [call, receipt] = script_call();
        let lines = [
            call,
            receipt,
            line(
                "assistant",
                "",
                r#"{"type":"tool_use","id":"p","name":"Poll","input":{}}"#,
            ),
            line(
                "user",
                "",
                &format!(r#"{{"type":"tool_result","tool_use_id":"p","content":"{envelope}"}}"#),
            ),
            line(
                "assistant",
                r#""isVirtual":true,"#,
                r#"{"type":"tool_use","id":"e","name":"Edit","input":{"file_path":"/w/a.rs"}}"#,
            ),
            line(
                "user",
                r#""isVirtual":true,"toolUseResult":{"structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":2,"lines":["-a","+b","+c"]}]},"#,
                r#"{"type":"tool_result","tool_use_id":"e","content":""}"#,
            ),
        ];

        let got = read(&lines);

        let rows: Vec<_> = got
            .iter()
            .map(|row| {
                (
                    row.name.as_str(),
                    row.output.as_deref(),
                    row.failed,
                    row.millis,
                )
            })
            .collect();
        assert_eq!(
            (
                rows,
                got.first()
                    .map(summary)
                    .map(|sum| (sum.edited, sum.added, sum.removed))
            ),
            (
                vec![
                    ("REPL", Some("TypeError: a < b"), true, Some(1500)),
                    ("Poll", Some(""), false, None)
                ],
                Some((1, 2, 1))
            )
        );
    }
}
