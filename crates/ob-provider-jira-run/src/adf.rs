//! Atlassian Document Format to markdown, as far as a reader needs it.

use serde_json::Value;

/// A Jira text field: the v2 API gives a string, the v3 API a document.
pub(crate) fn markdown(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(node @ Value::Object(_)) => block(node).trim_end().to_owned(),
        _ => String::new(),
    }
}

fn kind(node: &Value) -> &str {
    node.get("type").and_then(Value::as_str).unwrap_or_default()
}

fn children(node: &Value) -> impl Iterator<Item = &Value> {
    node.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node.get("attrs")?.get(name)?.as_str()
}

fn blocks(node: &Value) -> String {
    children(node)
        .map(block)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn inline(node: &Value) -> String {
    let nodes: Vec<&Value> = children(node).collect();
    nodes
        .chunk_by(|left, right| {
            kind(left) == "text" && kind(right) == "text" && left.get("marks") == right.get("marks")
        })
        .map(|run| match run {
            [first, ..] if kind(first) == "text" => {
                marked(&run.iter().map(|node| raw(node)).collect::<String>(), first)
            }
            _ => run.iter().map(|node| span(node)).collect(),
        })
        .collect()
}

fn raw(node: &Value) -> &str {
    node.get("text").and_then(Value::as_str).unwrap_or_default()
}

fn escaped(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .map(|word| match word.split_once("://") {
            // a backslash would become part of the address, which never opens emphasis or an entity
            Some((scheme, rest)) => [
                backslashed(scheme, SYNTAX),
                "://".to_owned(),
                backslashed(rest, ADDRESS_SYNTAX),
            ]
            .concat(),
            None => backslashed(word, SYNTAX),
        })
        .collect()
}

const SYNTAX: &str = "\\`*_~[]<>!&";
const ADDRESS_SYNTAX: &str = "\\`*[]<>";

fn backslashed(text: &str, syntax: &str) -> String {
    text.chars()
        .flat_map(|ch| syntax.contains(ch).then_some('\\').into_iter().chain([ch]))
        .collect()
}

/// Keeps a paragraph's line from reading as a heading, list or rule.
fn line_escaped(line: &str) -> String {
    // markdown reads a marker after indentation too, and four spaces would make code
    let line = line.trim_start();
    let rest = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let number = line.trim_end_matches(rest);
    match rest.chars().next() {
        Some('#' | '+' | '-' | '=') if number.is_empty() => format!("\\{line}"),
        Some('.' | ')') if !number.is_empty() => format!("{number}\\{rest}"),
        _ => line.to_owned(),
    }
}

fn backticks(text: &str, at_least: usize) -> String {
    let longest = text
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    "`".repeat(longest.saturating_add(1).max(at_least))
}

/// The text lines of a paragraph, none reading as a block. A break at its end would leave a bare backslash.
fn paragraph(node: &Value) -> String {
    inline(node)
        .trim_end_matches("\\\n")
        .split('\n')
        .map(line_escaped)
        .collect::<Vec<_>>()
        .join("\n")
}

fn code_block(node: &Value) -> String {
    let code: String = children(node).map(raw).collect();
    let fence = backticks(&code, 3);
    let language = attr(node, "language").unwrap_or_default();
    format!("{fence}{language}\n{code}\n{fence}")
}

fn tasks(node: &Value) -> String {
    children(node)
        .map(|item| match kind(item) {
            "taskList" => prefixed(&tasks(item), "  ", "  "),
            kind => {
                let mark = match (kind, attr(item, "state")) {
                    ("decisionItem", _) => "",
                    (_, Some("DONE")) => "[x] ",
                    _ => "[ ] ",
                };
                format!("- {mark}{}", paragraph(item).replace('\n', "\n  "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn block(node: &Value) -> String {
    match kind(node) {
        "paragraph" => paragraph(node),
        "heading" => {
            let level = node
                .pointer("/attrs/level")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6);
            let marks = "#".repeat(usize::try_from(level).unwrap_or(1));
            format!("{marks} {}", inline(node).trim_end_matches("\\\n"))
        }
        "bulletList" => list(node, |_| "- ".to_owned()),
        "orderedList" => {
            let start = node
                .pointer("/attrs/order")
                .and_then(Value::as_u64)
                .map_or(1, |order| usize::try_from(order).unwrap_or(1));
            list(node, |index| format!("{}. ", start.saturating_add(index)))
        }
        "taskList" | "decisionList" => tasks(node),
        "codeBlock" => code_block(node),
        "expand" | "nestedExpand" => [
            attr(node, "title")
                .filter(|title| !title.is_empty())
                .map_or_default(|title| format!("**{}**", escaped(title))),
            blocks(node),
        ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n"),
        "blockquote" | "panel" => prefixed(&blocks(node), "> ", "> "),
        "rule" => "---".to_owned(),
        "table" => table(node),
        "mediaSingle" | "mediaGroup" | "media" | "mediaInline" => "[attachment]".to_owned(),
        "blockCard" | "embedCard" => attr(node, "url").unwrap_or_default().to_owned(),
        "text" | "hardBreak" | "mention" | "emoji" | "inlineCard" | "status" | "date" => span(node),
        _ => blocks(node),
    }
}

fn span(node: &Value) -> String {
    match kind(node) {
        "text" => marked(raw(node), node),
        "hardBreak" => "\\\n".to_owned(),
        "mention" | "status" => escaped(attr(node, "text").unwrap_or_default()),
        "emoji" => escaped(
            attr(node, "text")
                .or_else(|| attr(node, "shortName"))
                .unwrap_or_default(),
        ),
        "date" => attr(node, "timestamp")
            .and_then(|stamp| ob_time::iso_ms(stamp.parse().ok()?))
            .map_or_default(|mut time| {
                time.truncate(10);
                time
            }),
        "mediaInline" => "[attachment]".to_owned(),
        "inlineCard" => attr(node, "url").unwrap_or_default().to_owned(),
        _ => block(node),
    }
}

/// Marks go inside the run's edge spaces, where markdown still reads them.
fn marked(text: &str, node: &Value) -> String {
    let marks: Vec<&Value> = node
        .get("marks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let core = text.trim();
    if core.is_empty() {
        return text.to_owned();
    }
    let lead = text.strip_suffix(text.trim_start()).unwrap_or_default();
    let trail = text.strip_prefix(text.trim_end()).unwrap_or_default();
    let verbatim = marks.iter().any(|mark| kind(mark) == "code");
    let body = if verbatim {
        let fence = backticks(core, 1);
        let pad = if core.contains('`') { " " } else { "" };
        format!("{fence}{pad}{core}{pad}{fence}")
    } else {
        escaped(core)
    };
    let body = marks.iter().fold(body, |body, mark| match kind(mark) {
        "strong" => format!("**{body}**"),
        "em" => format!("*{body}*"),
        "strike" => format!("~~{body}~~"),
        "link" => attr(mark, "href").map_or_else(
            || body.clone(),
            |href| format!("[{body}]({})", destination(href)),
        ),
        _ => body,
    });
    format!("{lead}{body}{trail}")
}

/// A link's address with what would end or split the destination percent-encoded.
fn destination(href: &str) -> String {
    href.chars()
        .map(|ch| match ch {
            ' ' | '(' | ')' | '<' | '>' => format!("%{:02X}", u32::from(ch)),
            '\n' | '\r' | '\t' => String::new(),
            _ => ch.to_string(),
        })
        .collect()
}

fn prefixed(text: &str, first: &str, rest: &str) -> String {
    text.lines()
        .enumerate()
        .map(|(index, line)| format!("{}{line}", if index == 0 { first } else { rest }))
        .collect::<Vec<_>>()
        .join("\n")
}

fn list(node: &Value, marker: impl Fn(usize) -> String) -> String {
    children(node)
        .enumerate()
        .map(|(index, item)| {
            let marker = marker(index);
            let indent = " ".repeat(marker.len());
            let body: String = children(item)
                .enumerate()
                .map(|(at, part)| {
                    let gap = match kind(part) {
                        _ if at == 0 => "",
                        "bulletList" | "orderedList" | "taskList" => "\n",
                        _ => "\n\n",
                    };
                    [gap.to_owned(), block(part)].concat()
                })
                .collect::<Vec<_>>()
                .concat();
            prefixed(&body, &marker, &indent)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The columns a cell covers, which markdown has no way to merge.
fn span_of(cell: &Value) -> usize {
    cell.pointer("/attrs/colspan")
        .and_then(Value::as_u64)
        .and_then(|span| usize::try_from(span).ok())
        .map_or(1, |span| span.clamp(1, 100))
}

fn table(node: &Value) -> String {
    let row = |row: &Value| {
        let cells: Vec<String> = children(row)
            .flat_map(|cell| {
                let text = blocks(cell)
                    .replace("\\\n", " ")
                    .replace('\n', " ")
                    .replace('|', "\\|");
                std::iter::once(text).chain(std::iter::repeat_n(
                    String::new(),
                    span_of(cell).saturating_sub(1),
                ))
            })
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut rows: Vec<String> = children(node).map(row).collect();
    if let Some(first) = children(node).next() {
        let rule = format!("|{}", " --- |".repeat(children(first).map(span_of).sum()));
        rows.insert(1, rule);
    }
    rows.join("\n")
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn para(text: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
    }

    #[rstest]
    #[case::string(json!("h1. Wiki"), "h1. Wiki")]
    #[case::missing(json!(null), "")]
    #[case::heading_and_text(
        json!({"type": "doc", "content": [
            {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Goal"}]},
            para("Keep it.")]}),
        "## Goal\n\nKeep it."
    )]
    #[case::nested_list(
        json!({"type": "bulletList", "content": [{"type": "listItem", "content": [
            para("one"),
            {"type": "orderedList", "content": [{"type": "listItem", "content": [para("two")]}]}]}]}),
        "- one\n  1. two"
    )]
    #[case::marks(
        json!({"type": "paragraph", "content": [{"type": "text", "text": "docs", "marks": [
            {"type": "strong"}, {"type": "link", "attrs": {"href": "https://a.test"}}]}]}),
        "[**docs**](https://a.test)"
    )]
    #[case::table(
        json!({"type": "table", "content": [
            {"type": "tableRow", "content": [{"type": "tableHeader", "content": [para("a")]}]},
            {"type": "tableRow", "content": [{"type": "tableCell", "content": [para("b")]}]}]}),
        "| a |\n| --- |\n| b |"
    )]
    #[case::ordered_from_three(
        json!({"type": "orderedList", "attrs": {"order": 3}, "content": [
            {"type": "listItem", "content": [para("c"), para("more")]}]}),
        "3. c\n   \n   more"
    )]
    #[case::fenced_code(
        json!({"type": "codeBlock", "content": [{"type": "text", "text": "```\na_b"}]}),
        "````\n```\na_b\n````"
    )]
    #[case::tasks(
        json!({"type": "taskList", "content": [
            {"type": "taskItem", "attrs": {"state": "DONE"}, "content": [
                {"type": "text", "text": "ship "}, {"type": "text", "text": "it"}]},
            {"type": "taskItem", "attrs": {"state": "TODO"}, "content": [{"type": "text", "text": "rest"}]}]}),
        "- [x] ship it\n- [ ] rest"
    )]
    #[case::plain_text_is_not_markdown(
        para("1. keep <a_b> *as is* at https://a.test/x_y"),
        "1\\. keep \\<a\\_b\\> \\*as is\\* at https://a.test/x_y"
    )]
    #[case::syntax_around_an_address(
        para("[d](https://a.test/x_y) *https://a.test* !a &"),
        "\\[d\\](https://a.test/x_y) \\*https://a.test\\* \\!a \\&"
    )]
    #[case::indented_marker(para("  # title"), "\\# title")]
    #[case::link_destination(
        json!({"type": "paragraph", "content": [{"type": "text", "text": "d", "marks": [
            {"type": "link", "attrs": {"href": "https://a.test/a)b c"}}]}]}),
        "[d](https://a.test/a%29b%20c)"
    )]
    #[case::mark_keeps_spaces_outside(
        json!({"type": "paragraph", "content": [
            {"type": "text", "text": "a"},
            {"type": "text", "text": " b ", "marks": [{"type": "strong"}]},
            {"type": "hardBreak"},
            {"type": "date", "attrs": {"timestamp": "0"}}]}),
        "a **b** \\\n1970-01-01"
    )]
    #[case::table_pipe_and_expand(
        json!({"type": "doc", "content": [
            {"type": "expand", "attrs": {"title": "More"}, "content": [para("in")]},
            {"type": "table", "content": [{"type": "tableRow", "content": [
                {"type": "tableCell", "content": [para("a|b")]}]}]}]}),
        "**More**\n\nin\n\n| a\\|b |\n| --- |"
    )]
    #[case::ends_on_a_break(
        json!({"type": "paragraph", "content": [{"type": "text", "text": "a"}, {"type": "hardBreak"}]}),
        "a"
    )]
    #[case::items_are_not_markdown(
        json!({"type": "decisionList", "content": [{"type": "decisionItem", "content": [
            {"type": "text", "text": "# decide"}, {"type": "hardBreak"}, {"type": "text", "text": "# note"}]}]}),
        "- \\# decide\\\n  \\# note"
    )]
    #[case::before_1970(json!({"type": "date", "attrs": {"timestamp": "-86400000"}}), "1969-12-31")]
    #[case::merged_header(
        json!({"type": "table", "content": [
            {"type": "tableRow", "content": [
                {"type": "tableHeader", "attrs": {"colspan": 2}, "content": [para("a")]}]},
            {"type": "tableRow", "content": [
                {"type": "tableCell", "content": [para("b")]}, {"type": "tableCell", "content": [para("c")]}]}]}),
        "| a |  |\n| --- | --- |\n| b | c |"
    )]
    fn turns_a_field_into_markdown(#[case] value: Value, #[case] expected: &str) {
        assert_eq!(markdown(Some(&value)), expected);
    }
}
