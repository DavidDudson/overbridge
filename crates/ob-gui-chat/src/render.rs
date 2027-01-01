use ob_gui_api::Token;
use ob_gui_views::{Span, ViewLine};

use crate::markdown::{plain, render};
use crate::transcript::{Block, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub width: usize,
    /// The rest folds into a count.
    pub tool_output_lines: usize,
}

/// No trailing blank line.
#[must_use]
pub fn block_lines(block: &Block, options: &Options) -> Vec<ViewLine> {
    let muted = Token::InkMuted;
    match block {
        Block::User { text } => text
            .lines()
            .chain(text.is_empty().then_some(""))
            .enumerate()
            .flat_map(|(index, raw)| {
                let first = if index == 0 {
                    ("> ", Token::Signal)
                } else {
                    ("  ", muted)
                };
                plain(raw, first, "  ", Token::Ink, options.width)
            })
            .collect(),
        Block::Assistant { text, .. } => render(text, options.width),
        Block::Thinking { text, .. } => text
            .lines()
            .flat_map(|raw| plain(raw, ("│ ", muted), "│ ", muted, options.width))
            .collect(),
        Block::Tool(tool) => tool_lines(tool, options),
        Block::Note { text } => plain(text, ("· ", muted), "  ", muted, options.width),
        Block::Error { text } => text
            .lines()
            .enumerate()
            .flat_map(|(index, raw)| {
                let prefix = if index == 0 { "! " } else { "  " };
                plain(
                    raw,
                    (prefix, Token::StatusFailed),
                    "  ",
                    Token::StatusFailed,
                    options.width,
                )
            })
            .collect(),
    }
}

fn tool_lines(tool: &Tool, options: &Options) -> Vec<ViewLine> {
    let marker = match (&tool.output, tool.failed) {
        (None, _) => Token::StatusRunning,
        (Some(_), true) => Token::StatusFailed,
        (Some(_), false) => Token::StatusDone,
    };
    let input = tool.input.lines().next().unwrap_or_default();
    let mut out = vec![ViewLine {
        spans: vec![
            Span::new("● ", marker),
            Span::new(tool.name.as_str(), Token::InkBright),
            Span::new(format!(" {input}"), Token::InkMuted),
        ],
        selected: false,
    }];
    if let Some(output) = &tool.output {
        let token = if tool.failed {
            Token::StatusFailed
        } else {
            Token::InkMuted
        };
        out.extend(
            output
                .lines()
                .take(options.tool_output_lines)
                .map(|raw| indented(ViewLine::plain(raw, token))),
        );
        let hidden = output
            .lines()
            .count()
            .saturating_sub(options.tool_output_lines);
        if hidden > 0 {
            out.push(indented(ViewLine::plain(
                format!("… {hidden} more lines"),
                Token::InkMuted,
            )));
        }
    }
    for child in &tool.children {
        out.extend(block_lines(child, options).into_iter().map(indented));
    }

    out
}

fn indented(mut line: ViewLine) -> ViewLine {
    line.spans.insert(0, Span::new("  ", Token::InkMuted));

    line
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const OPTIONS: Options = Options {
        width: 20,
        tool_output_lines: 2,
    };

    fn texts(block: &Block) -> Vec<String> {
        block_lines(block, &OPTIONS)
            .iter()
            .map(ViewLine::text)
            .collect()
    }

    fn tool(id: &str, output: Option<&str>, failed: bool, children: Vec<Block>) -> Block {
        Block::Tool(Box::new(Tool {
            id: id.to_owned(),
            name: "Bash".to_owned(),
            input: "ls\n-la".to_owned(),
            reason: "".into(),
            line: None,
            output: output.map(str::to_owned),
            failed,
            script: None,
            changed: None,
            millis: None,
            children,
        }))
    }

    #[test]
    fn a_tool_folds_long_output_and_nests_a_subagents_calls() {
        let block = tool(
            "a",
            Some("1\n2\n3\n4"),
            false,
            vec![tool("b", Some("x"), true, vec![])],
        );

        assert_eq!(
            texts(&block),
            [
                "● Bash ls",
                "  1",
                "  2",
                "  … 2 more lines",
                "  ● Bash ls",
                "    x"
            ]
        );
    }

    #[test]
    fn a_tool_mark_is_coloured_by_how_it_stands() {
        let marker = |block: &Block| {
            block_lines(block, &OPTIONS)
                .first()
                .and_then(|line| line.spans.first().map(|span| span.token))
        };

        assert_eq!(
            [
                marker(&tool("a", None, false, vec![])),
                marker(&tool("a", Some(""), true, vec![])),
                marker(&tool("a", Some(""), false, vec![])),
            ],
            [
                Some(Token::StatusRunning),
                Some(Token::StatusFailed),
                Some(Token::StatusDone)
            ]
        );
    }

    #[test]
    fn messages_get_their_prefix_and_wrap() {
        let user = Block::User {
            text: "one two three four five\nnext".to_owned(),
        };
        let error = Block::Error {
            text: "boom".to_owned(),
        };
        let thought = Block::Thinking {
            id: "t".to_owned(),
            text: "hm".to_owned(),
        };

        assert_eq!(texts(&user), ["> one two three four", "  five", "  next"]);
        assert_eq!(texts(&error), ["! boom"]);
        assert_eq!(texts(&thought), ["│ hm"]);
    }
}
