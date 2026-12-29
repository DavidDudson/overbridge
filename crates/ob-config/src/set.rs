//! `config set`: write one value into YAML text and leave every other line alone.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use granit_parser::{Event, Parser, StructureStyle};
use regex::Regex;
use serde_json::{Map, Value};

use crate::js::parse_yaml;

/// The message names the key or the line to edit by hand.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SetError(String);

impl From<String> for SetError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for SetError {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

/// A key with an empty value (no content or an empty mapping) is a block we may open.
const EMPTY_VALUES: [&str; 4] = ["", "~", "null", "{}"];

type Pattern = LazyLock<Option<Regex>>;

static LIST_ITEM: Pattern = LazyLock::new(|| Regex::new(r"^\s*-(\s|$)").ok());
static QUOTED_START: Pattern =
    LazyLock::new(|| Regex::new(r#"^\s*(?:"(?:[^"\\]|\\.)*"|'(?:[^']|'')*')"#).ok());
static FLOW_START: Pattern = LazyLock::new(|| Regex::new(r"^\s*[\[{]").ok());
static FLOW_OPENER: Pattern = LazyLock::new(|| Regex::new(r"[\[{,:]\s*$").ok());
static PLAIN_KEY: Pattern = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_./-]*$").ok());
static DOC_MARKER: Pattern = LazyLock::new(|| Regex::new(r"^---(\s|$)").ok());
static NOT_CONTENT: Pattern = LazyLock::new(|| Regex::new(r"^(---|\.\.\.|%)").ok());

fn is_match(pattern: &Pattern, text: &str) -> bool {
    pattern.as_ref().is_some_and(|regex| regex.is_match(text))
}

fn parses_to(yaml: &str, expected: &Value) -> bool {
    parse_yaml(yaml).is_ok_and(|got| &got == expected)
}

fn json_text(value: &Value) -> String {
    value.to_string()
}

/// Plain when that reads back the same, else JSON, which YAML reads as flow style.
#[must_use]
fn inline_yaml(value: &Value) -> String {
    if let Value::String(text) = value
        && !text.is_empty()
        && !text.contains(['\n', '\t'])
        && parses_to(&format!("k: {text}"), &serde_json::json!({ "k": text }))
    {
        return text.clone();
    }

    json_text(value)
}

fn yaml_key(key: &str) -> String {
    if is_match(&PLAIN_KEY, key)
        && parses_to(&format!("k: {key}"), &serde_json::json!({ "k": key }))
    {
        key.to_owned()
    } else {
        json_text(&Value::String(key.to_owned()))
    }
}

/// `[...]` and `{...}` are YAML flow collections and a quoted string is that string.
///
/// A number, `true`, `false` or `null`
/// written exactly so takes that type; anything else stays the string as typed, so a command keeps a ` # ...` or `: ` and
/// `1.10` stays `1.10`.
#[must_use]
pub fn parse_config_value(text: &str) -> Value {
    let trimmed = text.trim();
    let keep = || Value::String(text.to_owned());
    let Ok(value) = parse_yaml(text) else {
        return keep();
    };
    let quoted = trimmed.chars().count() >= 2
        && ["\"", "'"]
            .iter()
            .any(|quote| trimmed.starts_with(quote) && trimmed.ends_with(quote));

    if is_match(&FLOW_START, trimmed) || (quoted && value.is_string()) {
        return if value.is_null() { keep() } else { value };
    }

    match &value {
        Value::Null if trimmed == "null" => Value::Null,
        Value::Bool(flag) if flag.to_string() == trimmed => value,
        Value::Number(number) if number.to_string() == trimmed => value,
        Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_) => keep(),
    }
}

fn is_content(line: &str) -> bool {
    !line.trim().is_empty() && !line.trim_start().starts_with('#')
}

fn is_list_item(line: &str) -> bool {
    is_match(&LIST_ITEM, line)
}

fn indent_of(line: &str) -> usize {
    line.len().saturating_sub(line.trim_start().len())
}

const fn next(count: usize) -> usize {
    count.saturating_add(1)
}

fn line_at(lines: &[String], at: usize) -> &str {
    lines.get(at).map_or("", String::as_str)
}

fn before(lines: &[String], at: usize) -> Vec<String> {
    lines.iter().take(at).cloned().collect()
}

fn after(lines: &[String], at: usize) -> Vec<String> {
    lines.iter().skip(at).cloned().collect()
}

#[derive(Clone)]
struct ValueAndComment {
    value: String,
    /// With the whitespace before it, or empty.
    comment: String,
}

#[derive(Clone)]
struct KeyLine {
    indent: usize,
    key: String,
    /// Quotes included.
    key_text: String,
    rest: ValueAndComment,
}

fn quoted_end(rest: &str) -> usize {
    QUOTED_START
        .as_ref()
        .and_then(|regex| regex.find(rest))
        .map_or(0, |found| found.end())
}

fn comment_start(rest: &str) -> Option<usize> {
    let from = quoted_end(rest);
    let flow = is_match(&FLOW_START, rest);
    let mut quote: Option<char> = None;
    let mut previous: Option<char> = None;

    for (at, ch) in rest.char_indices() {
        let prior = previous;

        previous = Some(ch);

        if at < from {
            continue;
        }

        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }

        let opener = rest
            .get(..at)
            .is_some_and(|head| is_match(&FLOW_OPENER, head));

        if flow && (ch == '"' || ch == '\'') && opener {
            quote = Some(ch);
        } else if ch == '#' && prior.is_none_or(char::is_whitespace) {
            return Some(at);
        }
    }

    None
}

fn split_comment(rest: &str) -> ValueAndComment {
    let Some(at) = comment_start(rest) else {
        return ValueAndComment {
            value: rest.trim().to_owned(),
            comment: String::new(),
        };
    };
    let head = rest.get(..at).unwrap_or_default();
    let value = head.trim_end();
    let lead = head.get(value.len()..).unwrap_or_default();
    let lead = if lead.is_empty() { " " } else { lead };

    ValueAndComment {
        value: value.trim().to_owned(),
        comment: format!("{lead}{}", rest.get(at..).unwrap_or_default()),
    }
}

fn key_line(line: &str, key: &str, start: usize, end: usize) -> Option<KeyLine> {
    let mut bounds = line.char_indices().map(|(at, _)| at).chain([line.len()]);
    let from = bounds.nth(start)?;
    let to = end
        .checked_sub(next(start))
        .and_then(|skip| bounds.nth(skip))?;
    let pad = line.get(..from)?;

    if !pad
        .split_whitespace()
        .all(|token| token.starts_with(['&', '!']))
    {
        return None;
    }
    let key_text = line.get(from..to)?.trim_end();
    let tail = line.get(from.saturating_add(key_text.len())..)?;
    let rest = tail.trim_start().strip_prefix(':')?;

    Some(KeyLine {
        indent: start,
        key: key.to_owned(),
        key_text: key_text.to_owned(),
        rest: split_comment(rest.trim_start()),
    })
}

enum Open {
    Mapping { block: bool, key_next: bool },
    Sequence,
}

fn scalar_key(
    event: &Event<'_>,
    span: granit_parser::Span,
    lines: &[String],
) -> Option<(usize, KeyLine)> {
    let Event::Scalar { value, .. } = event else {
        return None;
    };

    if span.start.line() != span.end.line() {
        return None;
    }
    let at = span.start.line().saturating_sub(1);

    key_line(line_at(lines, at), value, span.start.col(), span.end.col()).map(|line| (at, line))
}

fn block_keys(text: &str, lines: &[String]) -> BTreeMap<usize, KeyLine> {
    let mut keys = BTreeMap::new();
    let mut open: Vec<Open> = Vec::new();

    for (event, span) in Parser::new_from_str(text).map_while(Result::ok) {
        if matches!(event, Event::MappingEnd { .. } | Event::SequenceEnd { .. }) {
            open.pop();
            continue;
        }

        if !matches!(
            event,
            Event::Scalar { .. }
                | Event::Alias { .. }
                | Event::MappingStart { .. }
                | Event::SequenceStart { .. }
        ) {
            continue;
        }
        let mut in_key = false;

        if let Some(Open::Mapping { block, key_next }) = open.last_mut() {
            in_key = *block && *key_next;
            *key_next = !*key_next;
        }

        if let Event::MappingStart { style, .. } = event {
            open.push(Open::Mapping {
                block: style == StructureStyle::Block,
                key_next: true,
            });
        } else if let Event::SequenceStart { .. } = event {
            open.push(Open::Sequence);
        } else if in_key {
            keys.extend(scalar_key(&event, span, lines));
        }
    }

    keys
}

fn block_end(lines: &[String], start: usize, indent: usize, end: usize) -> usize {
    let is_child =
        |line: &str| indent_of(line) > indent || (indent_of(line) == indent && is_list_item(line));
    let stop = (next(start)..end)
        .find(|&at| is_content(line_at(lines, at)) && !is_child(line_at(lines, at)))
        .unwrap_or(end);

    (next(start)..stop)
        .rev()
        .find(|&at| is_content(line_at(lines, at)))
        .unwrap_or(start)
}

fn indent_step_of(lines: &[String]) -> usize {
    lines
        .iter()
        .filter(|line| is_content(line) && indent_of(line) > 0)
        .map(|line| indent_of(line))
        .min()
        .unwrap_or(2)
}

fn set_in(base: Option<&Value>, path: &[&str], value: &Value) -> Value {
    let Some((first, rest)) = path.split_first() else {
        return value.clone();
    };
    let mut object: Map<String, Value> =
        base.and_then(Value::as_object).cloned().unwrap_or_default();
    let inner = set_in(object.get(*first), rest, value);

    object.insert((*first).to_owned(), inner);
    Value::Object(object)
}

/// Half-open.
#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

struct Frame<'path> {
    span: Span,
    parent_indent: usize,
    depth: usize,
    parent_path: &'path str,
}

struct Edit<'path> {
    path: &'path [&'path str],
    value_text: String,
    indent_step: usize,
    keys: BTreeMap<usize, KeyLine>,
}

struct Block {
    content: Vec<usize>,
    child_indent: usize,
    at_child: Vec<usize>,
}

fn block_of(lines: &[String], frame: &Frame<'_>) -> Block {
    let content: Vec<usize> = (frame.span.start..frame.span.end.min(lines.len()))
        .filter(|&at| {
            let line = line_at(lines, at);

            is_content(line) && !is_match(&NOT_CONTENT, line)
        })
        .collect();
    let child_indent = content
        .iter()
        .map(|&at| indent_of(line_at(lines, at)))
        .min()
        .unwrap_or(frame.parent_indent);
    let at_child = content
        .iter()
        .copied()
        .filter(|&at| indent_of(line_at(lines, at)) == child_indent)
        .collect();

    Block {
        content,
        child_indent,
        at_child,
    }
}

impl Edit<'_> {
    fn segment(&self, depth: usize) -> &str {
        self.path.get(depth).copied().unwrap_or_default()
    }

    const fn last_depth(&self, depth: usize) -> bool {
        next(depth) >= self.path.len()
    }

    fn apply(&self, lines: &[String], frame: &Frame<'_>) -> Result<Vec<String>, SetError> {
        let segment = self.segment(frame.depth);
        let key_path = if frame.parent_path.is_empty() {
            segment.to_owned()
        } else {
            format!("{}.{segment}", frame.parent_path)
        };
        let owner = if frame.parent_path.is_empty() {
            "the file"
        } else {
            frame.parent_path
        };
        let block = block_of(lines, frame);

        if let Some(&first) = block.at_child.first()
            && is_list_item(line_at(lines, first))
        {
            return Err(format!(
                "{owner} is a list, not a block mapping (line {}). Edit it by hand",
                next(first)
            )
            .into());
        }

        let mut found = None;

        for &at in block
            .at_child
            .iter()
            .filter(|&&at| !is_list_item(line_at(lines, at)))
        {
            let line = self.keys.get(&at).ok_or_else(|| {
                format!(
                    "{owner} is not a block mapping (line {}). Edit it by hand",
                    next(at)
                )
            })?;

            if found.is_none() && line.key == segment {
                found = Some((at, line.clone()));
            }
        }

        let Some((found_at, line)) = found else {
            return Ok(self.insert(lines, frame, &block));
        };

        self.replace_or_descend(lines, frame, &block, (found_at, line, key_path))
    }

    fn replace_or_descend(
        &self,
        lines: &[String],
        frame: &Frame<'_>,
        block: &Block,
        (found_at, line, key_path): (usize, KeyLine, String),
    ) -> Result<Vec<String>, SetError> {
        let last = block_end(lines, found_at, block.child_indent, frame.span.end);
        let pad = " ".repeat(line.indent);

        if self.last_depth(frame.depth) {
            let mut out = before(lines, found_at);

            out.push(format!(
                "{pad}{}: {}{}",
                line.key_text, self.value_text, line.rest.comment
            ));
            out.extend(after(lines, next(last)));

            return Ok(out);
        }

        if !EMPTY_VALUES.contains(&line.rest.value.as_str()) {
            return Err(format!(
                "{key_path} is written inline as '{}', not as a block mapping. Edit it by hand",
                line.rest.value
            )
            .into());
        }

        let mut rewritten = lines.to_vec();

        if !line.rest.value.is_empty()
            && let Some(slot) = rewritten.get_mut(found_at)
        {
            *slot = format!("{pad}{}:{}", line.key_text, line.rest.comment);
        }

        self.apply(
            &rewritten,
            &Frame {
                span: Span {
                    start: next(found_at),
                    end: next(last),
                },
                parent_indent: block.child_indent.saturating_add(self.indent_step),
                depth: next(frame.depth),
                parent_path: &key_path,
            },
        )
    }

    fn insert(&self, lines: &[String], frame: &Frame<'_>, block: &Block) -> Vec<String> {
        let rest: Vec<&str> = self.path.iter().skip(frame.depth).copied().collect();
        let added: Vec<String> = rest
            .iter()
            .enumerate()
            .map(|(step, key)| {
                let pad = " ".repeat(
                    block
                        .child_indent
                        .saturating_add(step.saturating_mul(self.indent_step)),
                );

                if next(step) == rest.len() {
                    format!("{pad}{}: {}", yaml_key(key), self.value_text)
                } else {
                    format!("{pad}{}:", yaml_key(key))
                }
            })
            .collect();
        let at = block
            .content
            .last()
            .map_or(frame.span.end, |&last| next(last));
        let mut out = before(lines, at);

        out.extend(added);
        out.extend(after(lines, at));

        out
    }
}

/// The 1-based line of `path`'s key in `text`, else of its nearest ancestor (a flow mapping has no lines of its own).
pub(crate) fn key_line_of(text: &str, path: &[&str]) -> Option<usize> {
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut open: Vec<KeyLine> = Vec::new();
    let mut best: Option<(usize, usize)> = None;

    for (at, key) in block_keys(text, &lines) {
        open.retain(|parent| parent.indent < key.indent);
        open.push(key);
        let depth = open.len();

        if depth <= path.len()
            && open
                .iter()
                .zip(path)
                .all(|(found, part)| found.key == *part)
            && best.is_none_or(|(deepest, _)| depth > deepest)
        {
            best = Some((depth, at.saturating_add(1)));
        }
    }

    best.map(|(_, line)| line)
}

/// Keeps every other line (comments and layout included). Edits block mappings only.
///
/// # Errors
/// The reason, when the path runs through a list, a flow mapping or a scalar, or when the result would change anything but `path`.
pub fn set_yaml_value(text: &str, path: &[&str], value: &Value) -> Result<String, SetError> {
    if path.is_empty() || path.contains(&"") {
        return Err(format!(
            "'{}' is not a key: use dotted names such as defaults.ide",
            path.join(".")
        )
        .into());
    }

    if text.contains('\r') {
        return Err("the file has CRLF line endings. Convert it to LF or edit it by hand".into());
    }

    let body = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<String> = if text.is_empty() {
        Vec::new()
    } else {
        body.split('\n').map(str::to_owned).collect()
    };
    let markers: Vec<usize> = (0..lines.len())
        .filter(|&at| is_match(&DOC_MARKER, line_at(&lines, at)))
        .collect();
    let first_marker = markers.first().copied();

    if markers.len() > 1
        || first_marker.is_some_and(|marker| lines.iter().take(marker).any(|line| is_content(line)))
    {
        return Err("the file holds more than one YAML document. Edit it by hand".into());
    }

    let edit = Edit {
        path,
        value_text: inline_yaml(value),
        indent_step: indent_step_of(&lines),
        keys: block_keys(body, &lines),
    };
    let edited = edit.apply(
        &lines,
        &Frame {
            span: Span {
                start: first_marker.map_or(0, next),
                end: lines.len(),
            },
            parent_indent: 0,
            depth: 0,
            parent_path: "",
        },
    )?;
    let result = format!("{}\n", edited.join("\n"));
    let original = if text.trim().is_empty() {
        None
    } else {
        parse_yaml(text).ok()
    };

    if !parses_to(&result, &set_in(original.as_ref(), path, value)) {
        return Err(format!(
            "could not set {} without changing other keys. Edit the file by hand",
            path.join(".")
        )
        .into());
    }

    Ok(result)
}

/// What `config get` prints: `String(value)` for a scalar, `JSON.stringify(value)` for an array or mapping.
#[must_use]
pub fn render_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(_) | Value::Object(_) => crate::js::stringify(value),
        Value::Number(number) => number
            .as_f64()
            .map_or_else(|| number.to_string(), crate::js::fmt_num),
        Value::Bool(_) | Value::Null => value.to_string(),
    }
}
