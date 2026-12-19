//! A transcript block as styled lines.

use ob_gui_api::Token;
use ob_gui_views::{Span, ViewLine};

use crate::markdown::{plain, render};
use crate::transcript::{Block, Tool};

/// How a block is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Characters per line before text wraps.
    pub width: usize,
    /// Lines of a tool's output shown before the rest folds into a count.
    pub tool_output_lines: usize,
}

/// The lines of `block`, with no blank line after it.
#[must_use]
pub fn block_lines(block: &Block, options: &Options) -> Vec<ViewLine> {
    let muted = Token::MutedForeground;
    match block {
        Block::User { text } => text
            .lines()
            .chain(text.is_empty().then_some(""))
            .enumerate()
            .flat_map(|(index, raw)| {
                let first = if index == 0 {
                    ("> ", Token::Accent)
                } else {
                    ("  ", muted)
                };
                plain(raw, first, "  ", Token::Foreground, options.width)
            })
            .collect(),
        Block::Assistant { text, .. } => render(text, options.width),
        Block::Thinking { text, .. } => text
            .lines()
            .flat_map(|raw| plain(raw, ("│ ", muted), "│ ", muted, options.width))
            .collect(),
        Block::Tool(tool) => tool_lines(tool, options),
        Block::Error { text } => text
            .lines()
            .enumerate()
            .flat_map(|(index, raw)| {
                let prefix = if index == 0 { "! " } else { "  " };
                plain(
                    raw,
                    (prefix, Token::Danger),
                    "  ",
                    Token::Danger,
                    options.width,
                )
            })
            .collect(),
    }
}

fn tool_lines(tool: &Tool, options: &Options) -> Vec<ViewLine> {
    let marker = match (&tool.output, tool.failed) {
        (None, _) => Token::Warning,
        (Some(_), true) => Token::Danger,
        (Some(_), false) => Token::Success,
    };
    let input = tool.input.lines().next().unwrap_or_default();
    let mut out = vec![ViewLine {
        spans: vec![
            Span::new("● ", marker),
            Span::new(tool.name.as_str(), Token::Accent),
            Span::new(format!(" {input}"), Token::MutedForeground),
        ],
        selected: false,
    }];
    if let Some(output) = &tool.output {
        let token = if tool.failed {
            Token::Danger
        } else {
            Token::MutedForeground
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
                Token::MutedForeground,
            )));
        }
    }
    for child in &tool.children {
        out.extend(block_lines(child, options).into_iter().map(indented));
    }

    out
}

fn indented(mut line: ViewLine) -> ViewLine {
    line.spans
        .insert(0, Span::new("  ", Token::MutedForeground));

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
        Block::Tool(Tool {
            id: id.to_owned(),
            name: "Bash".to_owned(),
            input: "ls\n-la".to_owned(),
            output: output.map(str::to_owned),
            failed,
            children,
        })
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
    fn a_running_tool_is_warning_and_a_failed_one_danger() {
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
                Some(Token::Warning),
                Some(Token::Danger),
                Some(Token::Success)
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
