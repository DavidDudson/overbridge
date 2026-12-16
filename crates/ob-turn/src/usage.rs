//! Token usage from Claude's transcripts. The hook reads the lines a turn appended and history keeps one `usage` record per
//! turn. Port of `src/usage.ts`.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::js::{num, num_field, obj_field, str_field, write_atomic};

/// A transcript this small with no saved offset is a new session, read whole; a larger one is earlier history, skipped.
pub const FRESH_TRANSCRIPT_BYTES: u64 = 256 * 1024;

/// The most one Stop reads: the newest part of an unread transcript.
pub const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;

/// Token counts, summed over some API calls.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TokenTotals {
    pub input: f64,
    pub output: f64,
    pub cache_create: f64,
    pub cache_create_1h: f64,
    pub cache_read: f64,
    pub thinking: f64,
    pub calls: f64,
    pub web_search: f64,
    pub web_fetch: f64,
}

impl TokenTotals {
    fn add(&mut self, t: &Self) {
        self.input += t.input;
        self.output += t.output;
        self.cache_create += t.cache_create;
        self.cache_create_1h += t.cache_create_1h;
        self.cache_read += t.cache_read;
        self.thinking += t.thinking;
        self.calls += t.calls;
        self.web_search += t.web_search;
        self.web_fetch += t.web_fetch;
    }

    fn put(&self, o: &mut Map<String, Value>) {
        for (key, value) in [
            ("input", self.input),
            ("output", self.output),
            ("cacheCreate", self.cache_create),
            ("cacheCreate1h", self.cache_create_1h),
            ("cacheRead", self.cache_read),
            ("thinking", self.thinking),
            ("calls", self.calls),
            ("webSearch", self.web_search),
            ("webFetch", self.web_fetch),
        ] {
            o.insert(key.to_owned(), num(value));
        }
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        self.put(&mut o);

        Value::Object(o)
    }
}

/// A compaction the transcript records: what triggered it and the context size either side of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompactionNote {
    pub trigger: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
}

/// What one turn's new transcript lines add up to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnUsage {
    pub totals: TokenTotals,
    /// Calls by model name, in the order the models first appear.
    pub models: Vec<(String, f64)>,
    pub last_context: f64,
    pub peak_context: f64,
    pub sidechain_calls: f64,
    pub by_model: Option<Vec<(String, TokenTotals)>>,
    pub compactions: Vec<CompactionNote>,
    pub session: Option<String>,
}

impl TurnUsage {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        self.totals.put(&mut o);
        o.insert(
            "models".to_owned(),
            Value::Object(
                self.models
                    .iter()
                    .map(|(m, n)| (m.clone(), num(*n)))
                    .collect(),
            ),
        );
        o.insert("lastContext".to_owned(), num(self.last_context));
        o.insert("peakContext".to_owned(), num(self.peak_context));
        o.insert("sidechainCalls".to_owned(), num(self.sidechain_calls));

        if !self.compactions.is_empty() {
            let notes = self
                .compactions
                .iter()
                .map(|c| {
                    let mut n = Map::new();

                    if let Some(t) = &c.trigger {
                        n.insert("trigger".to_owned(), Value::from(t.as_str()));
                    }

                    for (key, v) in [("before", c.before), ("after", c.after)] {
                        if let Some(v) = v {
                            n.insert(key.to_owned(), num(v));
                        }
                    }

                    Value::Object(n)
                })
                .collect();
            o.insert("compactions".to_owned(), Value::Array(notes));
        }

        if let Some(s) = &self.session {
            o.insert("session".to_owned(), Value::from(s.as_str()));
        }

        if let Some(by) = &self.by_model {
            o.insert(
                "byModel".to_owned(),
                Value::Object(by.iter().map(|(m, t)| (m.clone(), t.to_json())).collect()),
            );
        }

        Value::Object(o)
    }
}

/// One API call as the transcript has it.
struct Call {
    totals: TokenTotals,
    model: String,
    side: bool,
    session: Option<String>,
}

fn call_of(usage: &Map<String, Value>, model: &str, side: bool, session: Option<&str>) -> Call {
    let count = |k: &str| num_field(usage, k).unwrap_or(0.0);
    let creation = obj_field(usage, "cache_creation");
    let details = obj_field(usage, "output_tokens_details");
    let server = obj_field(usage, "server_tool_use");
    let of =
        |o: Option<&Map<String, Value>>, k: &str| o.and_then(|o| num_field(o, k)).unwrap_or(0.0);

    Call {
        totals: TokenTotals {
            input: count("input_tokens"),
            output: count("output_tokens"),
            cache_create: count("cache_creation_input_tokens"),
            cache_create_1h: of(creation, "ephemeral_1h_input_tokens"),
            cache_read: count("cache_read_input_tokens"),
            thinking: of(details, "thinking_tokens"),
            calls: 1.0,
            web_search: of(server, "web_search_requests"),
            web_fetch: of(server, "web_fetch_requests"),
        },
        model: model.to_owned(),
        side,
        session: session.map(str::to_owned),
    }
}

/// Fold transcript text (JSONL) into usage. A streamed message is written several times with the same id, so the last
/// line per id counts once. Synthetic messages and lines that are not assistant messages are skipped. `None` when nothing
/// in `text` carries usage.
pub fn parse_usage(text: &str) -> Option<TurnUsage> {
    let mut calls: Vec<Call> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut compactions: Vec<CompactionNote> = Vec::new();
    let mut waiting: Option<usize> = None;
    let mut anonymous = 0_usize;

    for line in text.split('\n') {
        let boundary = line.contains("compact_boundary");

        if !boundary && !line.contains("\"usage\"") {
            continue;
        }

        let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if boundary && str_field(&raw, "subtype") == Some("compact_boundary") {
            let meta = obj_field(&raw, "compactMetadata");

            compactions.push(CompactionNote {
                trigger: meta
                    .and_then(|m| str_field(m, "trigger"))
                    .map(str::to_owned),
                before: meta.and_then(|m| num_field(m, "preTokens")),
                after: None,
            });
            waiting = Some(compactions.len() - 1);
            continue;
        }

        if str_field(&raw, "type") != Some("assistant") {
            continue;
        }

        let Some(message) = obj_field(&raw, "message") else {
            continue;
        };
        let (Some(usage), Some(model)) = (obj_field(message, "usage"), str_field(message, "model"))
        else {
            continue;
        };

        if model == "<synthetic>" {
            continue;
        }

        let id = str_field(message, "id").map_or_else(
            || {
                anonymous += 1;
                format!("#{}", anonymous - 1)
            },
            str::to_owned,
        );
        let call = call_of(
            usage,
            model,
            raw.get("isSidechain") == Some(&Value::Bool(true)),
            str_field(&raw, "sessionId"),
        );

        // the first main-thread call after a compaction shows how small it made the context
        if let (Some(w), false) = (waiting, call.side) {
            if let Some(note) = compactions.get_mut(w) {
                note.after =
                    Some(call.totals.input + call.totals.cache_create + call.totals.cache_read);
            }
            waiting = None;
        }

        if let Some(&at) = index.get(&id) {
            if let Some(slot) = calls.get_mut(at) {
                *slot = call;
            }
        } else {
            index.insert(id, calls.len());
            calls.push(call);
        }
    }

    if calls.is_empty() && compactions.is_empty() {
        return None;
    }

    let mut total = TurnUsage {
        compactions,
        ..TurnUsage::default()
    };
    let mut by_model: Vec<(String, TokenTotals)> = Vec::new();

    for call in &calls {
        total.totals.add(&call.totals);

        match by_model.iter_mut().find(|(m, _)| *m == call.model) {
            Some((_, t)) => t.add(&call.totals),
            None => by_model.push((call.model.clone(), call.totals)),
        }

        match total.models.iter_mut().find(|(m, _)| *m == call.model) {
            Some((_, n)) => *n += 1.0,
            None => total.models.push((call.model.clone(), 1.0)),
        }

        if call.session.is_some() {
            total.session.clone_from(&call.session);
        }

        if call.side {
            total.sidechain_calls += 1.0;
            continue;
        }

        total.last_context = call.totals.input + call.totals.cache_create + call.totals.cache_read;
        total.peak_context = total.peak_context.max(total.last_context);
    }

    if !calls.is_empty() {
        total.by_model = Some(by_model);
    }

    Some(total)
}

/// Where the hook remembers how far into a transcript it has read.
pub fn offset_file(meta: &Path, ws: &str) -> PathBuf {
    let name: String = ws
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();

    meta.join("usage").join(format!("{name}.json"))
}

/// Transcript lines read since the last call, and the context size the previous turn ended on (`remember_context`), when known.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub text: String,
    pub carry: Option<f64>,
}

fn read_range(path: &Path, from: u64, to: u64) -> io::Result<Vec<u8>> {
    let mut f = fs::File::open(path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.take(to.saturating_sub(from)).read_to_end(&mut buf)?;

    Ok(buf)
}

fn saved_offset(file: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&fs::read(file).ok()?).ok()? {
        Value::Object(o) => Some(o),
        _ => None,
    }
}

/// The transcript lines appended since the last call for `ws`, and the offset moves past them. A transcript that is new to `ws`
/// (another session) or shorter than the offset (rewritten) is read from the start only when it is small (a fresh session);
/// a large one is earlier history, so the offset jumps to its end and nothing is returned. One read is at most
/// `MAX_READ_BYTES`, the newest part. Only whole lines are read. `Ok(None)` when there is nothing, or the transcript is unreadable.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a saved offset is a non-negative byte count"
)]
pub fn take_transcript(meta: &Path, ws: &str, transcript: &str) -> io::Result<Option<Taken>> {
    let file = offset_file(meta, ws);
    let saved = saved_offset(&file).filter(|s| str_field(s, "path") == Some(transcript));
    let mut offset = saved
        .as_ref()
        .map_or(0, |s| num_field(s, "offset").unwrap_or(0.0).max(0.0) as u64);
    let mut carry = saved.as_ref().and_then(|s| num_field(s, "ctx"));

    let Ok(size) = fs::metadata(transcript).map(|m| m.len()) else {
        return Ok(None);
    };
    let mut seen = true;

    if size < offset {
        offset = 0;
        seen = false;
        carry = None;
    }

    let skipped = (!seen || offset == 0) && size > FRESH_TRANSCRIPT_BYTES;

    if !seen || offset == 0 {
        offset = if skipped { size } else { 0 };
    }

    let from = offset.max(size.saturating_sub(MAX_READ_BYTES));
    let chunk = read_range(Path::new(transcript), from, size)?;
    // a read that starts inside a line drops that partial line
    let start = if from > offset {
        chunk.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1)
    } else {
        0
    };
    let whole = chunk.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);

    if whole == 0 && !skipped {
        return Ok(None);
    }

    fs::create_dir_all(meta.join("usage"))?;
    let mut kept = Map::new();
    kept.insert("path".to_owned(), Value::from(transcript));
    kept.insert("offset".to_owned(), Value::from(from + whole as u64));

    // a skipped transcript is earlier history: its end context says nothing about the turn after it
    if let (Some(c), false) = (carry, skipped) {
        kept.insert("ctx".to_owned(), num(c));
    }

    write_atomic(&file, Value::Object(kept).to_string().as_bytes(), None)?;

    if whole <= start {
        return Ok(None);
    }

    let text = String::from_utf8_lossy(chunk.get(start..whole).unwrap_or_default()).into_owned();

    Ok(Some(Taken {
        text,
        carry: if skipped { None } else { carry },
    }))
}

/// The usage in the lines `take_transcript` returns.
pub fn take_usage(meta: &Path, ws: &str, transcript: &str) -> io::Result<Option<TurnUsage>> {
    Ok(take_transcript(meta, ws, transcript)?.and_then(|t| parse_usage(&t.text)))
}

/// Remember the context size a turn ended on, which the next `take_transcript` returns as `carry`. A no-op before the first read of a transcript.
pub fn remember_context(meta: &Path, ws: &str, transcript: &str, end: f64) -> io::Result<()> {
    let file = offset_file(meta, ws);

    let Some(mut saved) = saved_offset(&file).filter(|s| str_field(s, "path") == Some(transcript))
    else {
        return Ok(());
    };

    saved.insert("ctx".to_owned(), num(end));

    write_atomic(&file, Value::Object(saved).to_string().as_bytes(), None)
}
