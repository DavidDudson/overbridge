//! `<meta>/turn/<ws>.ring.json`: start tree from `UserPromptSubmit`, end tree and changed files from `Stop`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::js::{head16, is_js_space, num, num_field, squeeze, str_field, write_atomic};

/// First line, squeezed and cut.
pub const PROMPT_TITLE_CHARS: usize = 200;

pub const TURN_RING_MAX: usize = 20;

/// The mod stamps a turn's start on its own clock, slightly either side of the hook's.
pub const TURN_CLOCK_SKEW_MS: f64 = 2_000.0;

/// A bigger turn keeps its largest changes.
pub const MAX_TURN_FILES: usize = 100;

pub type Trees = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq)]
pub struct TurnFile {
    pub repo: String,
    pub path: String,
    pub added: f64,
    pub deleted: f64,
}

/// `end` is unset while the turn runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub at: f64,
    pub start: Trees,
    pub end: Option<Trees>,
    pub prompt: Option<String>,
    pub ended_at: Option<f64>,
    pub files: Option<Vec<TurnFile>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EndExtra {
    pub ended_at: Option<f64>,
    pub files: Option<Vec<TurnFile>>,
}

#[must_use]
pub fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("turn").join(format!("{ws}.ring.json"))
}

fn is_tree(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|right| right.is_ascii_digit() || (b'a'..=b'f').contains(&right))
}

fn tree_map(raw: Option<&Value>) -> Option<Trees> {
    let map = raw?.as_object()?;

    Some(
        map.iter()
            .filter_map(|(repo, tree)| {
                tree.as_str()
                    .filter(|text| is_tree(text))
                    .map(|text| (repo.clone(), text.to_owned()))
            })
            .collect(),
    )
}

fn file_of(item: &Value) -> Option<TurnFile> {
    let file = item.as_object()?;

    Some(TurnFile {
        repo: str_field(file, "repo")?.to_owned(),
        path: str_field(file, "path")?.to_owned(),
        added: num_field(file, "added")?,
        deleted: num_field(file, "deleted")?,
    })
}

/// Oldest first; empty when not a ring.
#[must_use]
pub fn parse(text: &str) -> Vec<Turn> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let opts = item.as_object()?;
            let at = num_field(opts, "at")?;
            let start = tree_map(opts.get("start"))?;

            Some(Turn {
                at,
                start,
                end: tree_map(opts.get("end")),
                prompt: str_field(opts, "prompt")
                    .filter(|path| !path.is_empty())
                    .map(str::to_owned),
                ended_at: num_field(opts, "endedAt"),
                files: opts
                    .get("files")
                    .and_then(Value::as_array)
                    .map(|fs| fs.iter().filter_map(file_of).collect()),
            })
        })
        .collect()
}

#[must_use]
pub fn read(meta: &Path, ws: &str) -> Vec<Turn> {
    fs::read(path(meta, ws)).map_or_else(
        |_| Vec::new(),
        |right| parse(&String::from_utf8_lossy(&right)),
    )
}

fn trees_json(trees: &Trees) -> Value {
    Value::Object(
        trees
            .iter()
            .map(|(rule, text)| (rule.clone(), Value::from(text.as_str())))
            .collect::<Map<_, _>>(),
    )
}

impl Turn {
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut opts = Map::new();
        opts.insert("at".to_owned(), num(self.at));
        opts.insert("start".to_owned(), trees_json(&self.start));

        if let Some(part) = &self.prompt {
            opts.insert("prompt".to_owned(), Value::from(part.as_str()));
        }

        if let Some(end) = &self.end {
            opts.insert("end".to_owned(), trees_json(end));
        }

        if let Some(at) = self.ended_at {
            opts.insert("endedAt".to_owned(), num(at));
        }

        if let Some(files) = &self.files {
            let rows = files
                .iter()
                .map(|file| {
                    let mut row = Map::new();
                    row.insert("repo".to_owned(), Value::from(file.repo.as_str()));
                    row.insert("path".to_owned(), Value::from(file.path.as_str()));
                    row.insert("added".to_owned(), num(file.added));
                    row.insert("deleted".to_owned(), num(file.deleted));
                    Value::Object(row)
                })
                .collect();
            opts.insert("files".to_owned(), Value::Array(rows));
        }

        Value::Object(opts)
    }
}

pub fn json(ring: &[Turn]) -> Value {
    Value::Array(ring.iter().map(Turn::to_json).collect())
}

/// A turn starting at the same time replaces the last (repeated prompt); the oldest fall off.
#[must_use]
pub fn start_turn(ring: &[Turn], at: f64, start: Trees, prompt: Option<String>) -> Vec<Turn> {
    let mut out: Vec<Turn> = ring
        .iter()
        .filter(|text| text.at.to_bits() != at.to_bits())
        .cloned()
        .collect();
    out.push(Turn {
        at,
        start,
        end: None,
        prompt: prompt.filter(|path| !path.is_empty()),
        ended_at: None,
        files: None,
    });
    let over = out.len().saturating_sub(TURN_RING_MAX);
    out.drain(..over);

    out
}

/// A turn already closed stays as it is.
#[must_use]
pub fn end_turn(ring: &[Turn], end: &Trees, extra: &EndExtra) -> Vec<Turn> {
    let last = ring.len().saturating_sub(1);

    ring.iter()
        .enumerate()
        .map(|(idx, text)| {
            if idx == last && text.end.is_none() {
                Turn {
                    end: Some(end.clone()),
                    ended_at: extra.ended_at.or(text.ended_at),
                    files: extra.files.clone().or_else(|| text.files.clone()),
                    ..text.clone()
                }
            } else {
                text.clone()
            }
        })
        .collect()
}

/// The newest that began at or before `ms`, within the clock skew.
#[must_use]
pub fn turn_at(ring: &[Turn], ms: f64) -> Option<&Turn> {
    ring.iter()
        .rev()
        .find(|text| text.at <= ms + TURN_CLOCK_SKEW_MS)
}

/// # Errors
///
/// The folder or file cannot be written.
pub fn write(meta: &Path, ws: &str, ring: &[Turn]) -> std::io::Result<()> {
    fs::create_dir_all(meta.join("turn"))?;

    write_atomic(
        &path(meta, ws),
        json(ring).to_string().as_bytes(),
        Some(0o600),
    )
}

/// `<task-notification>` prompts are named by summary, others by first non-blank line.
pub fn prompt_title(prompt: Option<&str>) -> Option<String> {
    let prompt = prompt.filter(|path| !path.is_empty());

    if let Some(named) = prompt
        .and_then(stop_hook_title)
        .or_else(|| prompt.and_then(notification_title))
    {
        return Some(named);
    }

    let line = prompt?
        .split('\n')
        .map(squeeze)
        .find(|list| !list.is_empty())?;

    Some(head16(&line, PROMPT_TITLE_CHARS))
}

fn stop_hook_title(prompt: &str) -> Option<String> {
    let start = prompt.trim_start_matches(is_js_space);
    let body = start.strip_prefix("Stop hook feedback:").or_else(|| {
        let notified = start.starts_with("<task-notification")
            && tag_text(start, "summary").as_deref() == Some("Stop hook feedback");
        let (_, error) = start.split_once("Stop hook blocking error from command \"")?;

        notified.then(|| error.split_once("\": ").map(|(_, said)| said))?
    })?;
    let body = body
        .split_once("</system-reminder>")
        .map_or(body, |(said, _)| said);
    let mut lines = body
        .split('\n')
        .map(squeeze)
        .filter(|line| !line.is_empty());
    let first = lines.next()?;
    let reason = first
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("]: "))
        .map_or(first.as_str(), |(_, said)| said);
    let heading = reason.strip_suffix(':').map(|head| {
        head.strip_suffix(')')
            .and_then(|aside| aside.rsplit_once(" ("))
            .map_or(head, |(name, _)| name)
    });
    let named = match heading.zip(lines.next()) {
        Some((heading, detail)) => format!("stop hook: {heading}: {detail}"),
        None => format!("stop hook: {reason}"),
    };

    Some(head16(&named, PROMPT_TITLE_CHARS))
}

/// Openings followed by whitespace or `>`.
fn notification_count(prompt: &str) -> usize {
    const TAG: &str = "<task-notification";

    prompt
        .match_indices(TAG)
        .filter(|(idx, _)| {
            prompt
                .get(idx.saturating_add(TAG.len())..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|ch| ch == '>' || is_js_space(ch))
        })
        .count()
}

/// First `<tag>...</tag>` match, whitespace squeezed.
fn tag_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let from = block.find(&open)?.saturating_add(open.len());
    let len = block.get(from..)?.find(&format!("</{tag}>"))?;

    Some(squeeze(block.get(from..from.saturating_add(len))?))
}

fn notification_title(prompt: &str) -> Option<String> {
    let count = notification_count(prompt);

    if count == 0
        || !prompt
            .trim_start_matches(is_js_space)
            .starts_with("<task-notification")
    {
        return None;
    }

    let id = tag_text(prompt, "task-id").filter(|text| !text.is_empty());
    let status = tag_text(prompt, "status").filter(|text| !text.is_empty());
    let named = tag_text(prompt, "summary").unwrap_or_else(|| {
        let joined = [status, id.map(|idx| format!("#{idx}"))]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");

        if joined.is_empty() {
            "finished".to_owned()
        } else {
            joined
        }
    });
    let more = if count > 1 {
        format!(" (+{} more)", count.saturating_sub(1))
    } else {
        String::new()
    };

    Some(head16(&format!("task: {named}{more}"), PROMPT_TITLE_CHARS))
}
