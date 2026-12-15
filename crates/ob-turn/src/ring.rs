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

pub fn ring_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("turn").join(format!("{ws}.ring.json"))
}

fn is_tree(s: &str) -> bool {
    (40..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn tree_map(raw: Option<&Value>) -> Option<Trees> {
    let map = raw?.as_object()?;

    Some(
        map.iter()
            .filter_map(|(repo, tree)| {
                tree.as_str()
                    .filter(|t| is_tree(t))
                    .map(|t| (repo.clone(), t.to_owned()))
            })
            .collect(),
    )
}

fn file_of(item: &Value) -> Option<TurnFile> {
    let f = item.as_object()?;

    Some(TurnFile {
        repo: str_field(f, "repo")?.to_owned(),
        path: str_field(f, "path")?.to_owned(),
        added: num_field(f, "added")?,
        deleted: num_field(f, "deleted")?,
    })
}

/// The recorded turns in `text`, oldest first; empty when it is not a ring.
pub fn parse_ring(text: &str) -> Vec<RingTurn> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let o = item.as_object()?;
            let at = num_field(o, "at")?;
            let start = tree_map(o.get("start"))?;

            Some(RingTurn {
                at,
                start,
                end: tree_map(o.get("end")),
                prompt: str_field(o, "prompt")
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned),
                ended_at: num_field(o, "endedAt"),
                files: o
                    .get("files")
                    .and_then(Value::as_array)
                    .map(|fs| fs.iter().filter_map(file_of).collect()),
            })
        })
        .collect()
}

/// The recorded turns, oldest first; empty when none, or when the file cannot be read.
pub fn read_ring(meta: &Path, ws: &str) -> Vec<RingTurn> {
    fs::read(ring_path(meta, ws))
        .map_or_else(|_| Vec::new(), |b| parse_ring(&String::from_utf8_lossy(&b)))
}

fn trees_json(trees: &Trees) -> Value {
    Value::Object(
        trees
            .iter()
            .map(|(r, t)| (r.clone(), Value::from(t.as_str())))
            .collect::<Map<_, _>>(),
    )
}

impl RingTurn {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("at".to_owned(), num(self.at));
        o.insert("start".to_owned(), trees_json(&self.start));

        if let Some(p) = &self.prompt {
            o.insert("prompt".to_owned(), Value::from(p.as_str()));
        }

        if let Some(end) = &self.end {
            o.insert("end".to_owned(), trees_json(end));
        }

        if let Some(at) = self.ended_at {
            o.insert("endedAt".to_owned(), num(at));
        }

        if let Some(files) = &self.files {
            let rows = files
                .iter()
                .map(|f| {
                    let mut row = Map::new();
                    row.insert("repo".to_owned(), Value::from(f.repo.as_str()));
                    row.insert("path".to_owned(), Value::from(f.path.as_str()));
                    row.insert("added".to_owned(), num(f.added));
                    row.insert("deleted".to_owned(), num(f.deleted));
                    Value::Object(row)
                })
                .collect();
            o.insert("files".to_owned(), Value::Array(rows));
        }

        Value::Object(o)
    }
}

pub fn ring_json(ring: &[RingTurn]) -> Value {
    Value::Array(ring.iter().map(RingTurn::to_json).collect())
}

/// The ring after a turn began at `at`; a turn that started at the same time replaces the one before (a repeat of the same prompt), and the oldest fall off.
pub fn start_turn(
    ring: &[RingTurn],
    at: f64,
    start: Trees,
    prompt: Option<String>,
) -> Vec<RingTurn> {
    let mut out: Vec<RingTurn> = ring
        .iter()
        .filter(|t| t.at.to_bits() != at.to_bits())
        .cloned()
        .collect();
    out.push(RingTurn {
        at,
        start,
        end: None,
        prompt: prompt.filter(|p| !p.is_empty()),
        ended_at: None,
        files: None,
    });
    let over = out.len().saturating_sub(TURN_RING_MAX);
    out.drain(..over);

    out
}

/// The ring with the newest turn closed at `end`; a turn already closed stays as it is.
pub fn end_turn(ring: &[RingTurn], end: &Trees, extra: &EndExtra) -> Vec<RingTurn> {
    let last = ring.len().saturating_sub(1);

    ring.iter()
        .enumerate()
        .map(|(i, t)| {
            if i == last && t.end.is_none() {
                RingTurn {
                    end: Some(end.clone()),
                    ended_at: extra.ended_at.or(t.ended_at),
                    files: extra.files.clone().or_else(|| t.files.clone()),
                    ..t.clone()
                }
            } else {
                t.clone()
            }
        })
        .collect()
}

/// The turn running when `ms` happened: the newest that began at or before it (within the clock skew); `None` when none did.
pub fn turn_at(ring: &[RingTurn], ms: f64) -> Option<&RingTurn> {
    ring.iter().rev().find(|t| t.at <= ms + TURN_CLOCK_SKEW_MS)
}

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
    let prompt = prompt.filter(|p| !p.is_empty());

    if let Some(named) = prompt.and_then(notification_title) {
        return Some(named);
    }

    let line = prompt?.split('\n').map(squeeze).find(|l| !l.is_empty())?;

    Some(head16(&line, PROMPT_TITLE_CHARS))
}

/// How many `<task-notification` openings (followed by whitespace or `>`) the prompt holds.
fn notification_count(prompt: &str) -> usize {
    const TAG: &str = "<task-notification";

    prompt
        .match_indices(TAG)
        .filter(|(i, _)| {
            prompt
                .get(i + TAG.len()..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|c| c == '>' || is_js_space(c))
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

    let id = tag_text(prompt, "task-id").filter(|s| !s.is_empty());
    let status = tag_text(prompt, "status").filter(|s| !s.is_empty());
    let named = tag_text(prompt, "summary").unwrap_or_else(|| {
        let joined = [status, id.map(|i| format!("#{i}"))]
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
