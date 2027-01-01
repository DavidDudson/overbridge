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
    children(node).map(span).collect()
}

fn block(node: &Value) -> String {
    match kind(node) {
        "paragraph" => inline(node),
        "heading" => {
            let level = node
                .pointer("/attrs/level")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6);
            let marks = "#".repeat(usize::try_from(level).unwrap_or(1));
            format!("{marks} {}", inline(node))
        }
        "bulletList" => list(node, |_| "- ".to_owned()),
        "orderedList" => list(node, |index| format!("{}. ", index.saturating_add(1))),
        "codeBlock" => format!(
            "```{}\n{}\n```",
            attr(node, "language").unwrap_or_default(),
            inline(node)
        ),
        "blockquote" | "panel" => prefixed(&blocks(node), "> ", "> "),
        "rule" => "---".to_owned(),
        "table" => table(node),
        "mediaSingle" | "mediaGroup" | "media" => "[attachment]".to_owned(),
        "blockCard" | "embedCard" => attr(node, "url").unwrap_or_default().to_owned(),
        "text" | "hardBreak" | "mention" | "emoji" | "inlineCard" | "status" => span(node),
        _ => blocks(node),
    }
}

fn span(node: &Value) -> String {
    match kind(node) {
        "text" => marked(node),
        "hardBreak" => "\n".to_owned(),
        "mention" | "status" => attr(node, "text").unwrap_or_default().to_owned(),
        "emoji" => attr(node, "text")
            .or_else(|| attr(node, "shortName"))
            .unwrap_or_default()
            .to_owned(),
        "inlineCard" => attr(node, "url").unwrap_or_default().to_owned(),
        _ => block(node),
    }
}

fn marked(node: &Value) -> String {
    let text = node.get("text").and_then(Value::as_str).unwrap_or_default();
    node.get("marks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .fold(text.to_owned(), |text, mark| match kind(mark) {
            "strong" => format!("**{text}**"),
            "em" => format!("*{text}*"),
            "code" => format!("`{text}`"),
            "strike" => format!("~~{text}~~"),
            "link" => {
                attr(mark, "href").map_or_else(|| text.clone(), |href| format!("[{text}]({href})"))
            }
            _ => text,
        })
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
            let body = children(item).map(block).collect::<Vec<_>>().join("\n");
            prefixed(&body, &marker, &indent)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn table(node: &Value) -> String {
    let row = |row: &Value| {
        let cells: Vec<String> = children(row)
            .map(|cell| blocks(cell).replace('\n', " "))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut rows: Vec<String> = children(node).map(row).collect();
    if let Some(first) = children(node).next() {
        let rule = format!("|{}", " --- |".repeat(children(first).count()));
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
    fn turns_a_field_into_markdown(#[case] value: Value, #[case] expected: &str) {
        assert_eq!(markdown(Some(&value)), expected);
    }
}
