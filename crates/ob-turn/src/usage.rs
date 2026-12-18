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
    fn add(&mut self, text: &Self) {
        self.input += text.input;
        self.output += text.output;
        self.cache_create += text.cache_create;
        self.cache_create_1h += text.cache_create_1h;
        self.cache_read += text.cache_read;
        self.thinking += text.thinking;
        self.calls += text.calls;
        self.web_search += text.web_search;
        self.web_fetch += text.web_fetch;
    }

    fn put(&self, opts: &mut Map<String, Value>) {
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
            opts.insert(key.to_owned(), num(value));
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut opts = Map::new();
        self.put(&mut opts);

        Value::Object(opts)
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
pub struct Usage {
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

fn compaction_json(note: &CompactionNote) -> Value {
    let mut name = Map::new();

    if let Some(text) = &note.trigger {
        name.insert("trigger".to_owned(), Value::from(text.as_str()));
    }

    for (key, value) in [("before", note.before), ("after", note.after)] {
        if let Some(value) = value {
            name.insert(key.to_owned(), num(value));
        }
    }

    Value::Object(name)
}

impl Usage {
    pub fn to_json(&self) -> Value {
        let mut opts = Map::new();
        self.totals.put(&mut opts);
        opts.insert(
            "models".to_owned(),
            Value::Object(
                self.models
                    .iter()
                    .map(|(found, name)| (found.clone(), num(*name)))
                    .collect(),
            ),
        );
        opts.insert("lastContext".to_owned(), num(self.last_context));
        opts.insert("peakContext".to_owned(), num(self.peak_context));
        opts.insert("sidechainCalls".to_owned(), num(self.sidechain_calls));

        if !self.compactions.is_empty() {
            let notes = self.compactions.iter().map(compaction_json).collect();
            opts.insert("compactions".to_owned(), Value::Array(notes));
        }

        if let Some(str_val) = &self.session {
            opts.insert("session".to_owned(), Value::from(str_val.as_str()));
        }

        if let Some(by) = &self.by_model {
            opts.insert(
                "byModel".to_owned(),
                Value::Object(
                    by.iter()
                        .map(|(found, text)| (found.clone(), text.to_json()))
                        .collect(),
                ),
            );
        }

        Value::Object(opts)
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
    let count = |key: &str| num_field(usage, key).unwrap_or(0.0);
    let creation = obj_field(usage, "cache_creation");
    let details = obj_field(usage, "output_tokens_details");
    let server = obj_field(usage, "server_tool_use");
    let of = |opts: Option<&Map<String, Value>>, key: &str| {
        opts.and_then(|opts| num_field(opts, key)).unwrap_or(0.0)
    };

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

/// Calls and compactions folded from transcript lines so far.
#[derive(Default)]
struct UsageFold {
    calls: Vec<Call>,
    index: HashMap<String, usize>,
    compactions: Vec<CompactionNote>,
    waiting: Option<usize>,
    anonymous: usize,
}

impl UsageFold {
    fn fold_line(&mut self, line: &str) {
        let boundary = line.contains("compact_boundary");

        if !boundary && !line.contains("\"usage\"") {
            return;
        }

        let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(line) else {
            return;
        };

        if boundary && str_field(&raw, "subtype") == Some("compact_boundary") {
            self.compaction(&raw);
        } else if str_field(&raw, "type") == Some("assistant") {
            self.call(&raw);
        }
    }

    fn compaction(&mut self, raw: &Map<String, Value>) {
        let meta = obj_field(raw, "compactMetadata");

        self.compactions.push(CompactionNote {
            trigger: meta
                .and_then(|obj| str_field(obj, "trigger"))
                .map(str::to_owned),
            before: meta.and_then(|obj| num_field(obj, "preTokens")),
            after: None,
        });
        self.waiting = Some(self.compactions.len().saturating_sub(1));
    }

    fn call(&mut self, raw: &Map<String, Value>) {
        let Some(message) = obj_field(raw, "message") else {
            return;
        };
        let (Some(usage), Some(model)) = (obj_field(message, "usage"), str_field(message, "model"))
        else {
            return;
        };

        if model == "<synthetic>" {
            return;
        }

        let id = self.id_of(message);
        let call = call_of(
            usage,
            model,
            raw.get("isSidechain") == Some(&Value::Bool(true)),
            str_field(raw, "sessionId"),
        );

        self.note_context_after_compaction(&call);
        self.record(id, call);
    }

    /// The message id, or a fresh one for a message that has none.
    fn id_of(&mut self, message: &Map<String, Value>) -> String {
        str_field(message, "id").map_or_else(
            || {
                self.anonymous = self.anonymous.saturating_add(1);
                format!("#{}", self.anonymous.saturating_sub(1))
            },
            str::to_owned,
        )
    }

    /// The first main-thread call after a compaction shows how small it made the context.
    fn note_context_after_compaction(&mut self, call: &Call) {
        let (Some(word), false) = (self.waiting, call.side) else {
            return;
        };

        if let Some(note) = self.compactions.get_mut(word) {
            note.after =
                Some(call.totals.input + call.totals.cache_create + call.totals.cache_read);
        }
        self.waiting = None;
    }

    /// The last line per id counts once.
    fn record(&mut self, id: String, call: Call) {
        if let Some(&at) = self.index.get(&id) {
            if let Some(slot) = self.calls.get_mut(at) {
                *slot = call;
            }
        } else {
            self.index.insert(id, self.calls.len());
            self.calls.push(call);
        }
    }
}

/// Add one call to the running totals and the per-model tallies.
fn tally_call(total: &mut Usage, by_model: &mut Vec<(String, TokenTotals)>, call: &Call) {
    total.totals.add(&call.totals);

    match by_model.iter_mut().find(|(model, _)| *model == call.model) {
        Some((_, tail)) => tail.add(&call.totals),
        None => by_model.push((call.model.clone(), call.totals)),
    }

    match total.models.iter_mut().find(|(key, _)| *key == call.model) {
        Some((_, name)) => *name += 1.0,
        None => total.models.push((call.model.clone(), 1.0)),
    }

    if call.session.is_some() {
        total.session.clone_from(&call.session);
    }

    if call.side {
        total.sidechain_calls += 1.0;
        return;
    }

    total.last_context = call.totals.input + call.totals.cache_create + call.totals.cache_read;
    total.peak_context = total.peak_context.max(total.last_context);
}

/// Fold transcript text (JSONL) into usage.
///
/// A streamed message is written several times with the same id, so the last
/// line per id counts once. Synthetic messages and lines that are not assistant messages are skipped. `None` when nothing
/// in `text` carries usage.
#[must_use]
pub fn parse(text: &str) -> Option<Usage> {
    let mut fold = UsageFold::default();

    for line in text.split('\n') {
        fold.fold_line(line);
    }

    let UsageFold {
        calls, compactions, ..
    } = fold;

    if calls.is_empty() && compactions.is_empty() {
        return None;
    }

    let mut total = Usage {
        compactions,
        ..Usage::default()
    };
    let mut by_model: Vec<(String, TokenTotals)> = Vec::new();

    for call in &calls {
        tally_call(&mut total, &mut by_model, call);
    }

    if !calls.is_empty() {
        total.by_model = Some(by_model);
    }

    Some(total)
}

/// Where the hook remembers how far into a transcript it has read.
#[must_use]
pub fn offset_file(meta: &Path, ws: &str) -> PathBuf {
    let name: String = ws
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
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
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    file.take(to.saturating_sub(from)).read_to_end(&mut buf)?;

    Ok(buf)
}

fn saved_offset(file: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&fs::read(file).ok()?).ok()? {
        Value::Object(opts) => Some(opts),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            None
        }
    }
}

/// The transcript lines appended since the last call for `ws`; the offset moves past them.
///
/// A transcript that is new to `ws`
/// (another session) or shorter than the offset (rewritten) is read from the start only when it is small (a fresh session);
/// a large one is earlier history, so the offset jumps to its end and nothing is returned. One read is at most
/// `MAX_READ_BYTES`, the newest part. Only whole lines are read. `Ok(None)` when there is nothing, or the transcript is unreadable.
///
/// # Errors
///
/// The I/O error when the transcript range cannot be read or the offset file cannot be written.
pub fn take_transcript(meta: &Path, ws: &str, transcript: &str) -> io::Result<Option<Taken>> {
    let file = offset_file(meta, ws);
    let saved =
        saved_offset(&file).filter(|str_val| str_field(str_val, "path") == Some(transcript));
    let mut offset = saved
        .as_ref()
        .and_then(|str_val| str_val.get("offset"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut carry = saved.as_ref().and_then(|str_val| num_field(str_val, "ctx"));

    let Ok(size) = fs::metadata(transcript).map(|found| found.len()) else {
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
        chunk
            .iter()
            .position(|&right| right == b'\n')
            .map_or(0, |idx| idx.saturating_add(1))
    } else {
        0
    };
    let whole = chunk
        .iter()
        .rposition(|&right| right == b'\n')
        .map_or(0, |idx| idx.saturating_add(1));

    if whole == 0 && !skipped {
        return Ok(None);
    }

    fs::create_dir_all(meta.join("usage"))?;
    let mut kept = Map::new();
    kept.insert("path".to_owned(), Value::from(transcript));
    kept.insert(
        "offset".to_owned(),
        Value::from(from.saturating_add(u64::try_from(whole).unwrap_or(u64::MAX))),
    );

    // a skipped transcript is earlier history: its end context says nothing about the turn after it
    if let (Some(ch), false) = (carry, skipped) {
        kept.insert("ctx".to_owned(), num(ch));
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
///
/// # Errors
///
/// The errors of [`take_transcript`].
pub fn take(meta: &Path, ws: &str, transcript: &str) -> io::Result<Option<Usage>> {
    Ok(take_transcript(meta, ws, transcript)?.and_then(|tail| parse(&tail.text)))
}

/// Remember the context size a turn ended on, which the next `take_transcript` returns as `carry`. A no-op before the first read of a transcript.
///
/// # Errors
///
/// The I/O error when the offset file cannot be written.
pub fn remember_context(meta: &Path, ws: &str, transcript: &str, end: f64) -> io::Result<()> {
    let file = offset_file(meta, ws);

    let Some(mut saved) =
        saved_offset(&file).filter(|text| str_field(text, "path") == Some(transcript))
    else {
        return Ok(());
    };

    saved.insert("ctx".to_owned(), num(end));

    write_atomic(&file, Value::Object(saved).to_string().as_bytes(), None)
}
