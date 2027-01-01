//! A command's output: where its errors start, and the calls that have one to show.

use crate::transcript::{Block, Tool};

/// Whether a line of output reports a failure.
#[must_use]
pub fn is_error(line: &str) -> bool {
    let line = line.trim_start();
    [
        "error:", "error[", "Error:", "ERROR", "FAIL", "\u{2717}", "\u{2716}",
    ]
    .iter()
    .any(|start| line.starts_with(start))
        || ["panicked at", "FAILED", ": error:", ": error "]
            .iter()
            .any(|part| line.contains(part))
}

/// The index of the first line the errors view shows, one before the first error; none when no line reports one.
#[must_use]
pub fn errors_from(lines: &[&str]) -> Option<usize> {
    lines
        .iter()
        .position(|line| is_error(line))
        .map(|first| first.saturating_sub(1))
}

fn tools(blocks: &[Block]) -> impl DoubleEndedIterator<Item = &Tool> {
    blocks.iter().filter_map(|block| match block {
        Block::Tool(tool) => Some(tool.as_ref()),
        Block::User { .. }
        | Block::Assistant { .. }
        | Block::Thinking { .. }
        | Block::Error { .. }
        | Block::Note { .. } => None,
    })
}

/// The call `id`, at any depth.
#[must_use]
pub fn tool<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Tool> {
    tools(blocks).find_map(|call| {
        if call.id == id {
            Some(call)
        } else {
            tool(&call.children, id)
        }
    })
}

/// The newest command or script that has finished, a script's own calls before the script.
#[must_use]
pub fn last_command(blocks: &[Block]) -> Option<&Tool> {
    tools(blocks).rev().find_map(|call| {
        let own = matches!(call.name.as_str(), "Bash" | "REPL") && call.output.is_some();
        last_command(&call.children)
            .filter(|inner| inner.failed || !call.failed)
            .or_else(|| own.then_some(call))
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{ChatEvent, Transcript};

    #[test]
    fn errors_start_a_line_before_the_first_one() {
        // (case, output, first line shown)
        let cases = [
            ("make", "Checking a\nerror: bad\n  --> a.rs:1", Some(0)),
            ("rustc code", "a\nb\nerror[E0308]: types", Some(1)),
            ("test", "running 1\nt ... FAILED", Some(0)),
            ("tsc", "ok\nok\na.ts(1,2): error TS2322: no", Some(1)),
            ("panic", "thread 'a' panicked at a.rs:1", Some(0)),
            ("clean", "Compiling errors v1\nFinished", None),
        ];

        for (case, output, from) in cases {
            let lines: Vec<&str> = output.lines().collect();
            assert_eq!(errors_from(&lines), from, "{case}");
        }
    }

    #[test]
    fn a_call_is_found_at_any_depth_and_the_last_command_is_the_newest_one() {
        let start = |id: &str, parent: Option<&str>, name: &str| ChatEvent::ToolStart {
            id: id.to_owned(),
            parent: parent.map(str::to_owned),
            name: name.to_owned(),
            input: "ls".to_owned(),
            reason: String::new(),
        };
        let end = |id: &str, failed| ChatEvent::ToolEnd {
            id: id.to_owned(),
            output: "out".to_owned(),
            failed,
        };
        let mut transcript = Transcript::new();
        for event in [
            start("a", None, "Bash"),
            end("a", false),
            start("s", None, "REPL"),
            start("b", Some("s"), "Bash"),
            end("b", true),
            end("s", true),
            start("r", None, "Read"),
            end("r", false),
            start("running", None, "Bash"),
        ] {
            transcript.apply(event);
        }
        let blocks = transcript.blocks();

        assert_eq!(
            (
                tool(blocks, "b").map(|call| call.id.as_str()),
                tool(blocks, "none").map(|call| call.id.as_str()),
                last_command(blocks).map(|call| call.id.as_str()),
            ),
            (Some("b"), None, Some("b"))
        );
    }
}
