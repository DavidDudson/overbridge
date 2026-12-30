//! `--by calls`: the tool calls of the history files, newest first.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::filter::Criteria;
use crate::lean::Interner;
use crate::num::num;
use crate::record::{Claude, ContextCall, Record};
use crate::report::{added_text, clock, pad_end, pad_start};
use crate::summary::call_gave_up;
use crate::views::Tool;

/// A call with no end this long after it started was interrupted, not running.
const OPEN_MAX_MS: f64 = 600_000.0;

/// Newest calls the text lists; `--json` lists every one that matched.
pub(crate) const TEXT_LIMIT: usize = 200;

const PERF_CALLS: usize = 100;
const PERF_SLOW_MS: f64 = 60_000.0;
const PERF_LARGE_CHARS: f64 = 50_000.0;

/// One tool call: what it was (never its text), how it ended and how long it took.
#[derive(Debug, Clone)]
pub struct Call {
    pub ws: String,
    pub tool: String,
    pub start: f64,
    pub end: Option<f64>,
    pub failed: bool,
    pub cls: Option<String>,
    pub label: Option<String>,
    pub id: String,
    pub turn: u32,
    pub pattern: Option<String>,
    pub out: Option<f64>,
    pub err: Option<f64>,
    pub fail: Option<String>,
    pub ctx: Option<ContextCall>,
}

impl Call {
    /// The call as JSON; key order is fixed.
    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        let mut meta = Map::new();
        let mut put = |key: &str, value: Value| {
            meta.insert(key.to_owned(), value);
        };
        put("ws", Value::String(self.ws.clone()));
        put("tool", Value::String(self.tool.clone()));
        put("start", num(self.start));
        put("failed", Value::Bool(self.failed));
        put("id", Value::String(self.id.clone()));
        put("turn", num(f64::from(self.turn)));
        if let Some(value) = &self.cls {
            put("cls", Value::String(value.clone()));
        }
        if let Some(value) = &self.pattern {
            put("pattern", Value::String(value.clone()));
        }
        if let Some(value) = &self.label {
            put("label", Value::String(value.clone()));
        }
        if let Some(value) = self.end {
            put("end", num(value));
        }
        if let Some(value) = self.out {
            put("out", num(value));
        }
        if let Some(value) = self.err {
            put("err", num(value));
        }
        if let Some(value) = &self.fail {
            put("fail", Value::String(value.clone()));
        }
        if let Some(ch) = &self.ctx {
            put("ctx", context_json(ch));
        }
        Value::Object(meta)
    }
}

fn context_json(ch: &ContextCall) -> Value {
    let mut meta = Map::new();
    meta.insert("id".to_owned(), Value::String(ch.id.clone()));
    if let Some(time) = &ch.tool {
        meta.insert("tool".to_owned(), Value::String(time.clone()));
    }
    for (key, value) in [
        ("before", ch.before),
        ("after", ch.after),
        ("added", ch.added),
    ] {
        if let Some(value) = value {
            meta.insert(key.to_owned(), num(value));
        }
    }
    Value::Object(meta)
}

/// The context each call was recorded with, by call id (the last record wins).
pub(crate) fn contexts<'a>(
    records: impl IntoIterator<Item = &'a Record>,
) -> HashMap<&'a str, &'a ContextCall> {
    let mut out = HashMap::new();
    for row in records {
        if let Record::Context(ch) = row {
            for call in &ch.calls {
                out.insert(call.id.as_str(), call);
            }
        }
    }
    out
}

fn keep_tool(tool: Tool, name: &str) -> bool {
    match tool {
        Tool::All => true,
        Tool::Bash => name == "Bash",
        Tool::Repl => name == "REPL",
        Tool::Poll => name == "Poll",
    }
}

/// The call a `PreToolUse` row starts.
fn opened(ws: &str, name: &str, id: &str, turn: u32, row: &Claude) -> Call {
    Call {
        ws: ws.to_owned(),
        tool: name.to_owned(),
        start: row.at,
        end: None,
        failed: false,
        cls: row
            .cls
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        label: row
            .label
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        id: id.to_owned(),
        turn,
        pattern: row
            .pattern
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        out: None,
        err: None,
        fail: None,
        ctx: None,
    }
}

/// A repeated id replaces the call it opened, in place.
fn open_call(open: &mut Vec<Call>, call: Call) {
    if let Some(slot) = open.iter_mut().find(|ch| ch.id == call.id) {
        *slot = call;
    } else {
        open.push(call);
    }
}

/// The calls of one workspace folded record by record, so a reader can feed it appended records only.
#[derive(Debug, Clone, Default)]
pub struct CallFold {
    open: Vec<Call>,
    done: Vec<Call>,
    /// Where each closed id sits in `done`, for a context recorded after its call ended.
    done_at: HashMap<String, usize>,
    /// The context of a call that is still open.
    early: HashMap<String, ContextCall>,
    turn: u32,
}

impl CallFold {
    /// Fold one record of `ws`, keeping the calls of `tool`.
    pub fn push(&mut self, ws: &str, tool: Tool, row: &Record) {
        match row {
            Record::Context(context) => context.calls.iter().for_each(|call| self.context(call)),
            Record::Claude(row) => self.event(ws, tool, row),
            Record::Stage(_)
            | Record::Removed(_)
            | Record::Tasks(_)
            | Record::Turn(_)
            | Record::Reclaim(_)
            | Record::Denial(_)
            | Record::Subagent(_)
            | Record::Review(_)
            | Record::ReviewOutcome(_)
            | Record::Audit(_)
            | Record::Hook(_)
            | Record::Job(_)
            | Record::Request(_)
            | Record::EngineError(_)
            | Record::UsageSample(_)
            | Record::MachineSample(_)
            | Record::Spawns(_)
            | Record::LimitSample(_)
            | Record::Check(_)
            | Record::CheckReuse(_)
            | Record::Usage(_) => {}
        }
    }

    fn context(&mut self, call: &ContextCall) {
        if let Some(done) = self
            .done_at
            .get(&call.id)
            .and_then(|at| self.done.get_mut(*at))
        {
            done.ctx = Some(call.clone());
        } else if self.open.iter().any(|open| open.id == call.id) {
            self.early.insert(call.id.clone(), call.clone());
        }
    }

    fn event(&mut self, ws: &str, tool: Tool, row: &Claude) {
        if row.event == "Stop" || row.event == "UserPromptSubmit" {
            self.turn = self
                .turn
                .saturating_add(u32::from(row.event == "UserPromptSubmit"));
            self.open.clear();
            self.early.clear();
            return;
        }
        let (Some(name), Some(id)) = (row.tool.as_deref(), row.id.as_deref()) else {
            return;
        };
        if name.is_empty() || id.is_empty() || !keep_tool(tool, name) {
            return;
        }
        if row.event == "PreToolUse" {
            open_call(&mut self.open, opened(ws, name, id, self.turn, row));
        } else if let Some(done) = closed(&mut self.open, row, id, self.early.remove(id)) {
            self.done_at.insert(done.id.clone(), self.done.len());
            self.done.push(done);
        }
    }

    /// Keep only the closed calls `keep` accepts, and of those the `newest` by start.
    pub fn retain(&mut self, newest: usize, mut keep: impl FnMut(&Call) -> bool) {
        self.done.retain(|call| keep(call));
        if self.done.len() > newest {
            self.done
                .sort_by(|first, second| second.start.total_cmp(&first.start));
            self.done.truncate(newest);
        }
        self.done_at = self
            .done
            .iter()
            .enumerate()
            .map(|(at, call)| (call.id.clone(), at))
            .collect();
    }

    /// The closed calls, then those still open and young at `now`.
    pub fn calls(&self, now: f64) -> impl Iterator<Item = &Call> {
        self.done.iter().chain(
            self.open
                .iter()
                .filter(move |call| now - call.start < OPEN_MAX_MS),
        )
    }

    fn into_calls(self, now: f64) -> impl Iterator<Item = Call> {
        let young = self
            .open
            .into_iter()
            .filter(move |call| now - call.start < OPEN_MAX_MS);

        self.done.into_iter().chain(young)
    }
}

/// The open call a `PostToolUse` or `PostToolUseFailure` row finishes, if there is one.
fn closed(open: &mut Vec<Call>, row: &Claude, id: &str, ctx: Option<ContextCall>) -> Option<Call> {
    if row.event != "PostToolUse" && row.event != "PostToolUseFailure" {
        return None;
    }
    let at = open.iter().position(|ch| ch.id == id)?;
    let mut done = open.remove(at);
    done.end = Some(row.at);
    done.failed = row.event == "PostToolUseFailure";
    done.out = row.out;
    done.err = row.err;
    done.fail = row
        .fail
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    done.ctx = ctx;
    Some(done)
}

/// Whether `call`, found in a wider window, is also one of the window starting at `since` read at `now`.
#[must_use]
pub fn still_listed(call: &Call, since: f64, now: f64) -> bool {
    call.start >= since && (call.end.is_some() || now - call.start < OPEN_MAX_MS)
}

/// Every call of `tool` in `all` (records already limited to the window), newest first. A call still open shows only when young.
#[must_use]
pub fn recent<'a, R>(all: impl IntoIterator<Item = (&'a str, R)>, tool: Tool, now: f64) -> Vec<Call>
where
    R: IntoIterator<Item = &'a Record>,
{
    let mut calls: Vec<Call> = all
        .into_iter()
        .flat_map(|(ws, records)| {
            let mut fold = CallFold::default();
            records.into_iter().for_each(|row| fold.push(ws, tool, row));
            fold.into_calls(now)
        })
        .collect();
    calls.sort_by(|first, second| second.start.total_cmp(&first.start));
    calls
}

fn kind_of(ch: &Call) -> Option<String> {
    let word = ch.pattern.as_deref().or(ch.label.as_deref())?;
    (!word.is_empty()).then(|| format!("{}:{word}", ch.tool))
}

/// The calls `criteria` keeps, in their order. A call with no end yet is never slow; one with no recorded output size is never large.
#[must_use]
pub fn filtered(calls: &[Call], criteria: &Criteria) -> Vec<Call> {
    if criteria.is_empty() {
        return calls.to_vec();
    }
    let retried = criteria.retried.then(|| retried_ids(calls));
    calls
        .iter()
        .filter(|ch| {
            criteria
                .slower_than_ms
                .is_none_or(|ms| ch.end.is_some_and(|error| error - ch.start > ms))
                && (!criteria.failed || ch.failed)
                && retried
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&(ch.ws.as_str(), ch.id.as_str())))
                && criteria
                    .larger_than_chars
                    .is_none_or(|count| ch.out.unwrap_or(0.0) + ch.err.unwrap_or(0.0) > count)
        })
        .cloned()
        .collect()
}

/// The calls whose next call of the same turn started after they ended and was of the same kind.
#[must_use]
fn retried_ids<'a>(
    calls: impl IntoIterator<Item = &'a Call>,
) -> std::collections::HashSet<(&'a str, &'a str)> {
    let mut groups: HashMap<(&str, u32), Vec<&Call>> = HashMap::new();
    for ch in calls {
        groups
            .entry((ch.ws.as_str(), ch.turn))
            .or_default()
            .push(ch);
    }
    let mut retried = std::collections::HashSet::new();
    for mut list in groups.into_values() {
        list.sort_by(|first, second| first.start.total_cmp(&second.start));
        for (idx, item) in list.iter().enumerate() {
            let own = kind_of(item);
            let end = item.end.unwrap_or(item.start);
            let next = list
                .iter()
                .skip(idx.saturating_add(1))
                .find(|count| count.start >= end);
            if own.is_some()
                && let Some(next) = next
                && kind_of(next) == own
            {
                retried.insert((item.ws.as_str(), item.id.as_str()));
            }
        }
    }
    retried
}

/// What the perf lists read of one call.
#[derive(Debug, Clone, Copy)]
struct Pick<'a> {
    ws: &'a str,
    id: &'a str,
    tool: &'a str,
    label: Option<&'a str>,
    start: f64,
    end: Option<f64>,
    /// Output and error characters, none with no recorded output size.
    chars: Option<f64>,
    failed: bool,
    large: bool,
}

impl<'a> Pick<'a> {
    fn of(ch: &'a Call) -> Self {
        Self {
            ws: &ch.ws,
            id: &ch.id,
            tool: &ch.tool,
            label: ch.label.as_deref(),
            start: ch.start,
            end: ch.end,
            chars: ch.out.map(|out| out + ch.err.unwrap_or(0.0)),
            failed: ch.failed && !call_gave_up(ch.label.as_deref(), ch.fail.as_deref()),
            large: ch.out.unwrap_or(0.0) + ch.err.unwrap_or(0.0) > PERF_LARGE_CHARS,
        }
    }
}

fn perf_row(ch: Pick<'_>, flags: [bool; 4]) -> Value {
    let [failed, slow, retried, large] = flags;
    let mut row = Map::new();
    let mut put = |key: &str, value: Value| {
        row.insert(key.to_owned(), value);
    };
    put("id", Value::String(ch.id.to_owned()));
    put("ws", Value::String(ch.ws.to_owned()));
    put("tool", Value::String(ch.tool.to_owned()));
    if let Some(value) = ch.label {
        put("label", Value::String(value.to_owned()));
    }
    put("at", num(ch.start));
    if let Some(end) = ch.end {
        put("ms", num(end - ch.start));
    }
    if let Some(chars) = ch.chars {
        put("chars", num(chars));
    }
    put("failed", Value::Bool(failed));
    put("slow", Value::Bool(slow));
    put("retried", Value::Bool(retried));
    put("large", Value::Bool(large));
    Value::Object(row)
}

/// The first `PERF_CALLS` of each perf list among `calls` (newest first, each with whether it was retried), with its flags.
fn picks<'a>(
    calls: impl Iterator<Item = (Pick<'a>, bool)>,
) -> impl Iterator<Item = (Pick<'a>, [bool; 4])> {
    let mut seen = [0_usize; 5];
    calls.filter_map(move |(ch, retried)| {
        let slow = ch.end.is_some_and(|end| end - ch.start > PERF_SLOW_MS);
        let (failed, large) = (ch.failed, ch.large);
        let mut keep = false;
        for (count, matches) in seen.iter_mut().zip([true, slow, failed, retried, large]) {
            if matches && *count < PERF_CALLS {
                *count = count.saturating_add(1);
                keep = true;
            }
        }
        keep.then_some((ch, [failed, slow, retried, large]))
    })
}

#[must_use]
pub(crate) fn perf_rows(calls: &[Call]) -> Vec<Value> {
    let retried = retried_ids(calls);
    picks(calls.iter().map(|ch| {
        let again = retried.contains(&(ch.ws.as_str(), ch.id.as_str()));
        (Pick::of(ch), again)
    }))
    .map(|(ch, flags)| perf_row(ch, flags))
    .collect()
}

/// A call a perf list may show, with whether a later call of its turn repeated it.
#[derive(Debug)]
pub(crate) struct Kept {
    id: Box<str>,
    tool: Arc<str>,
    label: Option<Arc<str>>,
    start: f64,
    end: Option<f64>,
    chars: Option<f64>,
    failed: bool,
    large: bool,
    retried: bool,
}

impl Kept {
    fn pick<'a>(&'a self, ws: &'a str) -> (Pick<'a>, bool) {
        let pick = Pick {
            ws,
            id: &self.id,
            tool: &self.tool,
            label: self.label.as_deref(),
            start: self.start,
            end: self.end,
            chars: self.chars,
            failed: self.failed,
            large: self.large,
        };
        (pick, self.retried)
    }
}

fn kept(calls: &[&Call], strings: &mut Interner) -> Vec<Kept> {
    let retried = retried_ids(calls.iter().copied());
    let mut out: Vec<Kept> = picks(calls.iter().map(|&ch| {
        let again = retried.contains(&(ch.ws.as_str(), ch.id.as_str()));
        (Pick::of(ch), again)
    }))
    .map(|(ch, [_, _, retried, _])| Kept {
        id: ch.id.into(),
        tool: strings.intern(ch.tool),
        label: ch.label.map(|label| strings.intern(label)),
        start: ch.start,
        end: ch.end,
        chars: ch.chars,
        failed: ch.failed,
        large: ch.large,
        retried,
    })
    .collect();
    out.shrink_to_fit();
    out
}

/// One workspace's all-time calls that the perf lists can show, as its open calls age out.
#[derive(Debug)]
pub(crate) struct Held {
    /// The start of the oldest call still open, with the calls shown while it is young; oldest first.
    open: Vec<(f64, Vec<Kept>)>,
    /// The calls shown once no call is open.
    ended: Vec<Kept>,
}

impl Held {
    pub(crate) fn new(ws: &str, records: &[&Record], now: f64, strings: &mut Interner) -> Self {
        let calls = recent([(ws, records.iter().copied())], Tool::All, now);
        let mut starts: Vec<f64> = calls
            .iter()
            .filter(|ch| ch.end.is_none())
            .map(|ch| ch.start)
            .collect();
        starts.sort_by(f64::total_cmp);
        starts.dedup();
        let mut shown = |from: Option<f64>| {
            let alive: Vec<&Call> = calls
                .iter()
                .filter(|ch| ch.end.is_some() || from.is_some_and(|from| ch.start >= from))
                .collect();
            kept(&alive, strings)
        };
        let open = starts
            .into_iter()
            .map(|from| (from, shown(Some(from))))
            .collect();
        Self {
            open,
            ended: shown(None),
        }
    }

    /// The calls at `now`, which is at or after the time they were held.
    pub(crate) fn at(&self, now: f64) -> &[Kept] {
        self.open
            .iter()
            .find(|(from, _)| now - from < OPEN_MAX_MS)
            .map_or(&self.ended, |(_, calls)| calls)
    }
}

/// The perf rows of every workspace's held calls, the lists in workspace order.
#[must_use]
pub(crate) fn held_rows<'a>(lists: impl Iterator<Item = (&'a str, &'a [Kept])>) -> Vec<Value> {
    let mut calls: Vec<(Pick<'a>, bool)> = lists
        .flat_map(|(ws, list)| list.iter().map(move |kept| kept.pick(ws)))
        .collect();
    calls.sort_by(|first, second| second.0.start.total_cmp(&first.0.start));
    picks(calls.into_iter())
        .map(|(ch, flags)| perf_row(ch, flags))
        .collect()
}

const fn result_word(ch: &Call) -> &'static str {
    match (ch.end, ch.failed) {
        (None, _) => "running",
        (_, true) => "failed",
        _ => "ok",
    }
}

fn call_line(ch: &Call, now: f64) -> String {
    let took = ch
        .end
        .map_or_else(|| "-".to_owned(), |error| clock(error - ch.start));
    let size = ch.out.map_or_else(
        || " ".repeat(7),
        |out| {
            pad_start(
                &format!("{}ch", crate::num::js_str(out + ch.err.unwrap_or(0.0))),
                7,
            )
        },
    );
    let ws: String = ch.ws.chars().take(24).collect();
    format!(
        "  {} ago  {} {} {} {} {} {}  {}",
        pad_start(&clock(now - ch.start), 5),
        pad_end(&ws, 24),
        pad_end(&ch.tool, 8),
        pad_end(result_word(ch), 7),
        pad_start(&took, 6),
        size,
        pad_start(&added_text(ch.ctx.as_ref().and_then(|elem| elem.added)), 7),
        ch.label.as_deref().unwrap_or(&ch.tool),
    )
}

/// A Poll result is the event wrapper (about 340 characters) around its payload: shorter than this, it carried no payload.
const EMPTY_POLL_CHARS: f64 = 400.0;

/// The counter on a `--tool poll` header: the context the matched Polls added and how many carried nothing, so a regression shows.
fn poll_counter(tool: Tool, kept: &[Call]) -> String {
    if tool != Tool::Poll {
        return String::new();
    }
    let added: f64 = kept.iter().filter_map(|ch| ch.ctx.as_ref()?.added).sum();
    let empty = kept
        .iter()
        .filter(|ch| ch.out.is_some_and(|out| out < EMPTY_POLL_CHARS))
        .count();
    format!(
        ", added {} tokens, {empty} empty",
        crate::report::token_text(Some(added))
    )
}

/// The text of `--by calls`: a header and the newest [`TEXT_LIMIT`] calls that matched.
#[must_use]
pub(crate) fn call_lines(
    read: usize,
    kept: &[Call],
    tool: Tool,
    criteria: &Criteria,
    now: f64,
) -> Vec<String> {
    let shown: Vec<&Call> = kept.iter().take(TEXT_LIMIT).collect();
    let name = match tool {
        Tool::All => "tool",
        Tool::Bash => "Bash",
        Tool::Repl => "REPL",
        Tool::Poll => "Poll",
    };
    let head = format!(
        "{} of {read} {name} calls{}{}{}",
        kept.len(),
        if criteria.is_empty() { "" } else { " match" },
        if kept.len() > shown.len() {
            format!(", newest {}", shown.len())
        } else {
            String::new()
        },
        poll_counter(tool, kept),
    );
    std::iter::once(head)
        .chain(shown.into_iter().map(|ch| call_line(ch, now)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(out: f64, added: f64) -> Call {
        Call {
            ws: "w".to_owned(),
            tool: "Poll".to_owned(),
            start: 0.0,
            end: Some(1.0),
            failed: false,
            cls: None,
            label: None,
            id: "p".to_owned(),
            turn: 1,
            pattern: None,
            out: Some(out),
            err: None,
            fail: None,
            ctx: Some(ContextCall {
                id: "p".to_owned(),
                tool: None,
                before: None,
                after: None,
                added: Some(added),
            }),
        }
    }

    #[test]
    fn a_perf_window_keeps_an_old_failure_past_the_newest_cap() {
        let calls: Vec<Call> = (0..150_u32)
            .map(|idx| Call {
                id: idx.to_string(),
                failed: idx == 120 || idx == 140,
                fail: (idx == 120).then(|| "exit 75: check queue".to_owned()),
                ..poll(10.0, 0.0)
            })
            .collect();

        let ids: Vec<String> = perf_rows(&calls)
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect();

        assert_eq!(
            (ids.len(), &ids[99..]),
            (101, ["99".to_owned(), "140".to_owned()].as_slice())
        );
    }

    #[test]
    fn poll_counter_sums_added_and_counts_empty() {
        let kept = [poll(340.0, 50.0), poll(9000.0, 2600.0), poll(380.0, 40.0)];
        assert_eq!(
            poll_counter(Tool::Poll, &kept),
            ", added 2.7k tokens, 2 empty"
        );
        assert_eq!(poll_counter(Tool::All, &kept), "");
    }
}
