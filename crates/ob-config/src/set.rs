//! `config set`: write one value into YAML text and leave every other line alone (`src/config-set.ts`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::js::parse_yaml;

/// Why a value cannot be set: the message names the key or the line to edit by hand.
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

/// A value is empty when it is no content or an empty mapping: a key with one is a block we may open.
const EMPTY_VALUES: [&str; 4] = ["", "~", "null", "{}"];

type Pattern = LazyLock<Option<Regex>>;

static LIST_ITEM: Pattern = LazyLock::new(|| Regex::new(r"^\s*-(\s|$)").ok());
static QUOTED_START: Pattern =
    LazyLock::new(|| Regex::new(r#"^\s*(?:"(?:[^"\\]|\\.)*"|'(?:[^']|'')*')"#).ok());
static FLOW_START: Pattern = LazyLock::new(|| Regex::new(r"^\s*[\[{]").ok());
static FLOW_OPENER: Pattern = LazyLock::new(|| Regex::new(r"[\[{,:]\s*$").ok());
static KEY_LINE: Pattern = LazyLock::new(|| {
    Regex::new(
        r#"^(\s*)("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^\s#'"\-\[{][^:#]*?|-[^\s:#][^:#]*?)\s*:(?:\s+(.*))?$"#,
    )
    .ok()
});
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

/// `value` as YAML on one line: plain when that reads back the same, else JSON, which YAML reads as flow style.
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

/// Read a value given on the command line.
///
/// `[...]` and `{...}` are YAML flow collections and a quoted string is that string; a number, `true`, `false`
/// or `null` written exactly so takes that type; anything else stays the string as typed, so a command keeps a
/// ` # ...` or `: ` and `1.10` stays `1.10`.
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

/// The value of a line and its trailing comment.
struct ValueAndComment {
    value: String,
    /// The trailing comment with the whitespace before it, or empty.
    comment: String,
}

struct KeyLine {
    indent: usize,
    key: String,
    /// The text the key is written as, quotes included.
    key_text: String,
    rest: ValueAndComment,
}

fn quoted_end(rest: &str) -> usize {
    QUOTED_START
        .as_ref()
        .and_then(|regex| regex.find(rest))
        .map_or(0, |found| found.end())
}

/// The byte index of the `#` that starts a comment, if any.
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

fn key_line(line: &str) -> Option<KeyLine> {
    let caps = KEY_LINE.as_ref()?.captures(line)?;
    let key_text = caps.get(2)?.as_str().to_owned();
    let key = if key_text.starts_with('"') {
        serde_json::from_str::<String>(&key_text).ok()?
    } else if key_text.starts_with('\'') {
        key_text
            .strip_prefix('\'')
            .and_then(|inner| inner.strip_suffix('\''))
            .unwrap_or_default()
            .replace("''", "'")
    } else {
        key_text.clone()
    };

    Some(KeyLine {
        indent: caps.get(1)?.as_str().len(),
        key,
        key_text,
        rest: split_comment(caps.get(3).map_or("", |rest| rest.as_str())),
    })
}

/// The index of the last line that belongs to the entry at `start`.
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

/// A half-open range of line indexes.
#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

/// Where in the path an edit is: the lines it may touch, how far in the parent sits, how deep it is and the dotted path so far.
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
}

/// The content lines of a mapping and the indent they sit at.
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
            let line = key_line(line_at(lines, at)).ok_or_else(|| {
                format!(
                    "{owner} is not a block mapping (line {}). Edit it by hand",
                    next(at)
                )
            })?;

            if found.is_none() && line.key == segment {
                found = Some((at, line));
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

/// Set `path` to `value` in the YAML `text`, keeping every other line (comments and layout included).
///
/// Edits block mappings only.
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

/// `String(value)` for a scalar and `JSON.stringify(value)` for an array or mapping: what `config get` prints.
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
