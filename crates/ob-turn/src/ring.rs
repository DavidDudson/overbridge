//! The ring of recent turns (`<meta>/turn/<ws>.ring.json`): each turn's start tree from `UserPromptSubmit`, its end tree and
//! changed files from `Stop`. Port of the ring half of `src/turn-snapshot.ts`.
//!
//! Difference: a turn is always written as `at, start, prompt, end, endedAt, files`; TypeScript's key order follows how the
//! turn was built. Both read either.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::js::{head16, is_js_space, num, num_field, squeeze, str_field, write_atomic};

/// How much of a prompt the turns panel keeps: its first line, squeezed and cut.
pub const PROMPT_TITLE_CHARS: usize = 200;

/// How many turns the ring keeps.
pub const TURN_RING_MAX: usize = 20;

/// The mod stamps a turn's start on its own clock, a little either side of the hook's.
pub const TURN_CLOCK_SKEW_MS: f64 = 2_000.0;

/// Files a turn's record names; a bigger turn keeps its largest changes.
pub const MAX_TURN_FILES: usize = 100;

/// Repo name to tree id, in the order written.
pub type Trees = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq)]
pub struct TurnFile {
    pub repo: String,
    pub path: String,
    pub added: f64,
    pub deleted: f64,
}

/// One turn's trees: where each repo stood when the prompt began, and when the turn stopped (unset while it runs).
#[derive(Debug, Clone, PartialEq)]
pub struct RingTurn {
    pub at: f64,
    pub start: Trees,
    pub end: Option<Trees>,
    pub prompt: Option<String>,
    pub ended_at: Option<f64>,
    pub files: Option<Vec<TurnFile>>,
}

/// What `end_turn` adds besides the end trees.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EndExtra {
    pub ended_at: Option<f64>,
    pub files: Option<Vec<TurnFile>>,
}

#[must_use]
pub fn ring_path(meta: &Path, ws: &str) -> PathBuf {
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

/// The recorded turns in `text`, oldest first; empty when it is not a ring.
#[must_use]
pub fn parse_ring(text: &str) -> Vec<RingTurn> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let opts = item.as_object()?;
            let at = num_field(opts, "at")?;
            let start = tree_map(opts.get("start"))?;

            Some(RingTurn {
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

/// The recorded turns, oldest first; empty when none, or when the file cannot be read.
#[must_use]
pub fn read_ring(meta: &Path, ws: &str) -> Vec<RingTurn> {
    fs::read(ring_path(meta, ws)).map_or_else(
        |_| Vec::new(),
        |right| parse_ring(&String::from_utf8_lossy(&right)),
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

impl RingTurn {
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

pub fn ring_json(ring: &[RingTurn]) -> Value {
    Value::Array(ring.iter().map(RingTurn::to_json).collect())
}

/// The ring after a turn began at `at`; a turn that started at the same time replaces the one before (a repeat of the same prompt), and the oldest fall off.
#[must_use]
pub fn start_turn(
    ring: &[RingTurn],
    at: f64,
    start: Trees,
    prompt: Option<String>,
) -> Vec<RingTurn> {
    let mut out: Vec<RingTurn> = ring
        .iter()
        .filter(|text| text.at.to_bits() != at.to_bits())
        .cloned()
        .collect();
    out.push(RingTurn {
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

/// The ring with the newest turn closed at `end`; a turn already closed stays as it is.
#[must_use]
pub fn end_turn(ring: &[RingTurn], end: &Trees, extra: &EndExtra) -> Vec<RingTurn> {
    let last = ring.len().saturating_sub(1);

    ring.iter()
        .enumerate()
        .map(|(idx, text)| {
            if idx == last && text.end.is_none() {
                RingTurn {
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

/// The turn running when `ms` happened: the newest that began at or before it (within the clock skew); `None` when none did.
#[must_use]
pub fn turn_at(ring: &[RingTurn], ms: f64) -> Option<&RingTurn> {
    ring.iter()
        .rev()
        .find(|text| text.at <= ms + TURN_CLOCK_SKEW_MS)
}

/// Write the turn `ring` for workspace `ws`.
///
/// # Errors
///
/// The I/O error when the folder cannot be created or the file cannot be written.
pub fn write_ring(meta: &Path, ws: &str, ring: &[RingTurn]) -> std::io::Result<()> {
    fs::create_dir_all(meta.join("turn"))?;

    write_atomic(
        &ring_path(meta, ws),
        ring_json(ring).to_string().as_bytes(),
        Some(0o600),
    )
}

/// How the first line of a prompt is named in the turns panel: `<task-notification>` prompts by their summary, others by their first non-blank line.
pub fn prompt_title(prompt: Option<&str>) -> Option<String> {
    let prompt = prompt.filter(|path| !path.is_empty());

    if let Some(named) = prompt.and_then(notification_title) {
        return Some(named);
    }

    let line = prompt?
        .split('\n')
        .map(squeeze)
        .find(|list| !list.is_empty())?;

    Some(head16(&line, PROMPT_TITLE_CHARS))
}

/// How many `<task-notification` openings (followed by whitespace or `>`) the prompt holds.
fn notification_count(prompt: &str) -> usize {
    const TAG: &str = "<task-notification";

    prompt
        .match_indices(TAG)
        .filter(|(idx, _)| {
            prompt
                .get(idx + TAG.len()..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|ch| ch == '>' || is_js_space(ch))
        })
        .count()
}

/// `<tag>(...)</tag>`'s first match, whitespace squeezed.
fn tag_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let from = block.find(&open)? + open.len();
    let len = block.get(from..)?.find(&format!("</{tag}>"))?;

    Some(squeeze(block.get(from..from + len)?))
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
        format!(" (+{} more)", count - 1)
    } else {
        String::new()
    };

    Some(head16(&format!("task: {named}{more}"), PROMPT_TITLE_CHARS))
}
