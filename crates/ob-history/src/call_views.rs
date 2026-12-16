//! `--by patterns|output|retries|repl|chains|failures|scripts|gates`: what each tool call was, cost and led to (`src/call-stats.ts`).
//!
//! `call_rows` pairs a call's start and end per workspace; the tallies fold the rows into the views.

use std::cmp::Reverse;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::num::{js_str, num, round_js, to_fixed};
use crate::record::{Claude, Record, Script};
use crate::report::pad_start;

/// The `--by` names of the call views, in the order the TypeScript command lists them.
pub(crate) const CALL_VIEWS: [&str; 8] = [
    "patterns", "output", "retries", "repl", "chains", "failures", "scripts", "gates",
];

/// Whether `by` names a call view.
#[must_use]
pub(crate) fn is_call_view(by: Option<&str>) -> bool {
    by.is_some_and(|second| CALL_VIEWS.contains(&second))
}

fn is_call(chr: &Claude) -> bool {
    matches!(
        chr.event.as_str(),
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
    ) && chr.id.is_some()
        && chr.tool.is_some()
}

/// A call that has started and not ended.
struct Open<'a> {
    id: &'a str,
    at: f64,
    turn: u32,
    pre: &'a Claude,
}

/// One finished call.
#[derive(Debug, Clone)]
pub(crate) struct CallRow {
    pub ws: String,
    pub id: String,
    pub tool: String,
    pub label: String,
    pub pattern: Option<String>,
    pub start: f64,
    pub end: f64,
    pub turn: u32,
    pub failed: bool,
    pub fail: Option<String>,
    pub out: f64,
    pub err: f64,
    pub lines: f64,
    pub script: Option<Script>,
    /// The REPL call this call ran inside, when its span lies within one.
    pub repl: Option<String>,
}

/// The finished calls of one workspace's records, in start order, each tied to the REPL call that ran it.
#[must_use]
pub(crate) fn call_rows(ws: &str, records: &[Record]) -> Vec<CallRow> {
    let mut open: Vec<Open<'_>> = Vec::new();
    let mut rows: Vec<CallRow> = Vec::new();
    let mut turn = 0_u32;
    for rec in records {
        let Record::Claude(rec) = rec else { continue };
        if rec.event == "UserPromptSubmit" {
            turn += 1;
        }
        if !is_call(rec) {
            continue;
        }
        let (Some(id), Some(tool)) = (rec.id.as_deref(), rec.tool.as_deref()) else {
            continue;
        };
        if rec.event == "PreToolUse" {
            let started = Open {
                id,
                at: rec.at,
                turn,
                pre: rec,
            };
            if let Some(slot) = open.iter_mut().find(|opts| opts.id == id) {
                *slot = started;
            } else {
                open.push(started);
            }
            continue;
        }
        let Some(at) = open.iter().position(|opts| opts.id == id) else {
            continue;
        };
        let began = open.remove(at);
        rows.push(CallRow {
            ws: ws.to_owned(),
            id: id.to_owned(),
            tool: tool.to_owned(),
            label: began
                .pre
                .label
                .clone()
                .or_else(|| rec.label.clone())
                .unwrap_or_default(),
            pattern: began.pre.pattern.clone(),
            start: began.at,
            end: rec.at,
            turn: began.turn,
            failed: rec.event == "PostToolUseFailure",
            fail: rec.fail.clone(),
            out: rec.out.unwrap_or(0.0),
            err: rec.err.unwrap_or(0.0),
            lines: rec.lines.unwrap_or(0.0),
            script: began.pre.script.clone(),
            repl: None,
        });
    }
    rows.sort_by(|left, second| {
        left.start
            .total_cmp(&second.start)
            .then(left.end.total_cmp(&second.end))
    });
    let repls: Vec<(String, f64, f64)> = rows
        .iter()
        .filter(|rec| rec.tool == "REPL")
        .map(|rec| (rec.id.clone(), rec.start, rec.end))
        .collect();
    for row in &mut rows {
        if row.tool != "REPL" {
            row.repl = repls
                .iter()
                .find(|path| path.1 <= row.start && row.end <= path.2)
                .map(|path| path.0.clone());
        }
    }
    rows
}

fn quantile(sorted: &[f64], query: f64) -> f64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into a list: a small non-negative whole number"
    )]
    let at = (query * sorted.len() as f64).floor() as usize;
    sorted
        .get(at.min(sorted.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0.0)
}

fn durations(list: &[&CallRow]) -> Vec<f64> {
    let mut data: Vec<f64> = list.iter().map(|rec| rec.end - rec.start).collect();
    data.sort_by(f64::total_cmp);
    data
}

fn key_of(rec: &CallRow) -> String {
    match (&rec.pattern, rec.label.is_empty()) {
        (Some(path), _) => path.clone(),
        (None, false) => format!("({})", rec.label),
        (None, true) => "(unknown)".to_owned(),
    }
}

fn label_of(rec: &CallRow) -> String {
    if rec.label.is_empty() {
        "(unknown)".to_owned()
    } else {
        rec.label.clone()
    }
}

/// Values kept in the order their key first appeared in, as a JavaScript Map does.
struct Slots<Kind> {
    index: HashMap<String, usize>,
    items: Vec<Kind>,
}

impl<Kind> Slots<Kind> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            items: Vec::new(),
        }
    }

    /// Applies `update` to the value under `key`, first building it with `make` when the key is new.
    fn upsert(&mut self, key: String, make: impl FnOnce() -> Kind, update: impl FnOnce(&mut Kind)) {
        if let Some(item) = self.index.get(&key).and_then(|&at| self.items.get_mut(at)) {
            update(item);
            return;
        }
        let mut item = make();
        update(&mut item);
        self.index.insert(key, self.items.len());
        self.items.push(item);
    }
}

/// The rows by key, in the order each key first appeared.
fn group<'a>(rows: impl Iterator<Item = (String, &'a CallRow)>) -> Vec<(String, Vec<&'a CallRow>)> {
    let mut slots: Slots<(String, Vec<&'a CallRow>)> = Slots::new();
    for (key, row) in rows {
        slots.upsert(key.clone(), || (key, Vec::new()), |slot| slot.1.push(row));
    }
    slots.items
}

fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(kind, value)| (kind.to_owned(), value))
            .collect::<Map<_, _>>(),
    )
}

fn count(size: usize) -> Value {
    Value::from(size as u64)
}

/// The sum of the values; an empty list is +0, where `Iterator::sum` gives -0 and prints as `-0.0`.
fn total(values: impl Iterator<Item = f64>) -> f64 {
    values.sum::<f64>() + 0.0
}

fn sum(list: &[&CallRow], file: impl Fn(&CallRow) -> f64) -> f64 {
    total(list.iter().map(|rec| file(rec)))
}

fn bash_of<'a>(rows: &[&'a CallRow]) -> Vec<&'a CallRow> {
    rows.iter()
        .copied()
        .filter(|rec| rec.tool == "Bash")
        .collect()
}

#[derive(Debug, Clone)]
pub(crate) struct PatternTally {
    pub pattern: String,
    pub count: usize,
    pub ms: f64,
    pub p50: f64,
    pub p95: f64,
    pub failed: usize,
    pub in_repl: usize,
    pub out_chars: f64,
}

impl PatternTally {
    fn to_json(&self) -> Value {
        obj(vec![
            ("pattern", Value::String(self.pattern.clone())),
            ("count", count(self.count)),
            ("ms", num(self.ms)),
            ("p50", num(self.p50)),
            ("p95", num(self.p95)),
            ("failed", count(self.failed)),
            ("inRepl", count(self.in_repl)),
            ("outChars", num(self.out_chars)),
        ])
    }
}

/// Bash calls grouped by pattern, most-called first. Calls with no recorded pattern group under their label in parentheses.
#[must_use]
pub(crate) fn pattern_tallies(rows: &[&CallRow]) -> Vec<PatternTally> {
    let mut out: Vec<PatternTally> = group(
        rows.iter()
            .copied()
            .filter(|rec| rec.tool == "Bash")
            .map(|rec| (key_of(rec), rec)),
    )
    .into_iter()
    .map(|(pattern, list)| {
        let data = durations(&list);
        PatternTally {
            pattern,
            count: list.len(),
            ms: total(data.iter().copied()),
            p50: quantile(&data, 0.5),
            p95: quantile(&data, 0.95),
            failed: list.iter().filter(|rec| rec.failed).count(),
            in_repl: list.iter().filter(|rec| rec.repl.is_some()).count(),
            out_chars: sum(&list, |rec| rec.out + rec.err),
        }
    })
    .collect();
    out.sort_by(|left, second| {
        second
            .count
            .cmp(&left.count)
            .then(second.ms.total_cmp(&left.ms))
    });
    out
}

#[derive(Debug, Clone)]
pub(crate) struct OutputTally {
    pub key: String,
    pub count: usize,
    pub chars: f64,
    pub tokens: f64,
    pub max: f64,
}

/// What returned the most to context: every tool, Bash by pattern, ranked by total characters. Calls with no recorded size are left out.
#[must_use]
pub(crate) fn output_tallies(rows: &[&CallRow]) -> Vec<OutputTally> {
    let sized = rows
        .iter()
        .copied()
        .filter(|rec| rec.out + rec.err != 0.0 || rec.lines != 0.0)
        .map(|rec| {
            let key = if rec.tool == "Bash" {
                key_of(rec)
            } else {
                rec.tool.clone()
            };
            (key, rec)
        });
    let mut out: Vec<OutputTally> = group(sized)
        .into_iter()
        .map(|(key, list)| {
            let chars = sum(&list, |rec| rec.out + rec.err);
            OutputTally {
                key,
                count: list.len(),
                chars,
                tokens: (chars / 3.5).ceil(),
                max: list
                    .iter()
                    .map(|rec| rec.out + rec.err)
                    .fold(f64::NEG_INFINITY, f64::max),
            }
        })
        .collect();
    out.sort_by(|left, second| second.chars.total_cmp(&left.chars));
    out
}

#[derive(Debug, Clone)]
pub(crate) struct RetryTally {
    pub label: String,
    pub calls: usize,
    pub failed: usize,
    pub same: usize,
    pub tweaked: usize,
    pub other: usize,
    pub last: usize,
}

impl RetryTally {
    fn new(rec: &CallRow) -> Self {
        Self {
            label: label_of(rec),
            calls: 0,
            failed: 0,
            same: 0,
            tweaked: 0,
            other: 0,
            last: 0,
        }
    }

    /// What the next Bash call of the turn was after r failed.
    fn followed(&mut self, rec: &CallRow, next: Option<&CallRow>) {
        match next {
            None => self.last += 1,
            Some(size) if size.label == rec.label && size.pattern == rec.pattern => self.same += 1,
            Some(size) if size.label == rec.label => self.tweaked += 1,
            Some(_) => self.other += 1,
        }
    }
}

/// For each program, what followed its failures in the same turn.
#[must_use]
pub(crate) fn retry_tallies(rows: &[&CallRow]) -> Vec<RetryTally> {
    let bash = bash_of(rows);
    let mut by_turn: HashMap<(&str, u32), Vec<usize>> = HashMap::new();
    for (idx, rec) in bash.iter().enumerate() {
        by_turn
            .entry((rec.ws.as_str(), rec.turn))
            .or_default()
            .push(idx);
    }
    let mut slots: Slots<RetryTally> = Slots::new();
    for (idx, rec) in bash.iter().enumerate() {
        let next = by_turn.get(&(rec.ws.as_str(), rec.turn)).and_then(|ids| {
            ids.iter()
                .copied()
                .filter(|job| *job > idx)
                .find_map(|job| bash.get(job).copied().filter(|size| size.start >= rec.end))
        });
        slots.upsert(
            rec.label.clone(),
            || RetryTally::new(rec),
            |time| {
                time.calls += 1;
                if rec.failed {
                    time.failed += 1;
                    time.followed(rec, next);
                }
            },
        );
    }
    let mut out: Vec<RetryTally> = slots
        .items
        .into_iter()
        .filter(|time| time.failed > 0)
        .collect();
    out.sort_by_key(|time| Reverse(time.failed));
    out
}

#[derive(Debug, Clone)]
pub(crate) struct ReplTally {
    pub repl_calls: usize,
    pub repl_ms: f64,
    pub bash_calls: usize,
    pub inner_bash: usize,
    pub inner_ms: f64,
    pub top: Vec<PatternTally>,
    pub max_inner: usize,
}

/// How much of the Bash traffic is REPL scripts calling the shell, and what they run.
#[must_use]
pub(crate) fn repl_tally(rows: &[&CallRow]) -> ReplTally {
    let bash = bash_of(rows);
    let inner: Vec<&CallRow> = bash
        .iter()
        .copied()
        .filter(|rec| rec.repl.is_some())
        .collect();
    let repls: Vec<&CallRow> = rows
        .iter()
        .copied()
        .filter(|rec| rec.tool == "REPL")
        .collect();
    let mut per: HashMap<&str, usize> = HashMap::new();
    for id in inner.iter().filter_map(|rec| rec.repl.as_deref()) {
        *per.entry(id).or_default() += 1;
    }
    ReplTally {
        repl_calls: repls.len(),
        repl_ms: sum(&repls, |rec| rec.end - rec.start),
        bash_calls: bash.len(),
        inner_bash: inner.len(),
        inner_ms: sum(&inner, |rec| rec.end - rec.start),
        top: pattern_tallies(&inner).into_iter().take(15).collect(),
        max_inner: per.values().copied().max().unwrap_or(0),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ChainTally {
    pub pattern: String,
    pub runs: usize,
    pub calls: usize,
    pub max: usize,
    pub ms: f64,
}

/// Runs of `min_run` or more Bash calls in one turn with the same pattern, with no other call between them: candidates for one call.
#[must_use]
pub(crate) fn chain_tallies(rows: &[&CallRow], min_run: usize) -> Vec<ChainTally> {
    let bash = bash_of(rows);
    let mut slots: Slots<ChainTally> = Slots::new();
    let mut rest: &[&CallRow] = &bash;
    while let Some(first) = rest.first() {
        let key = key_of(first);
        let run = rest
            .iter()
            .take_while(|rec| rec.ws == first.ws && rec.turn == first.turn && key_of(rec) == key)
            .count();
        let (chunk, tail) = rest.split_at_checked(run).unwrap_or((rest, &[]));
        if run >= min_run {
            slots.upsert(
                key.clone(),
                || ChainTally {
                    pattern: key,
                    runs: 0,
                    calls: 0,
                    max: 0,
                    ms: 0.0,
                },
                |time| {
                    time.runs += 1;
                    time.calls += run;
                    time.max = time.max.max(run);
                    time.ms += sum(chunk, |rec| rec.end - rec.start);
                },
            );
        }
        rest = tail;
    }
    let mut out = slots.items;
    out.sort_by_key(|time| Reverse(time.calls));
    out
}

#[derive(Debug, Clone)]
pub(crate) struct FailureTally {
    pub label: String,
    pub fail: String,
    pub count: usize,
}

/// Failed calls by program and failure class. Calls with no recorded class show as unclassified.
#[must_use]
pub(crate) fn failure_tallies(rows: &[&CallRow]) -> Vec<FailureTally> {
    let mut slots: Slots<FailureTally> = Slots::new();
    for rec in rows.iter().filter(|rec| rec.failed) {
        let label = if rec.tool == "Bash" {
            label_of(rec)
        } else {
            rec.tool.clone()
        };
        let fail = rec
            .fail
            .clone()
            .unwrap_or_else(|| "unclassified".to_owned());
        slots.upsert(
            format!("{label}\0{fail}"),
            || FailureTally {
                label,
                fail,
                count: 0,
            },
            |time| time.count += 1,
        );
    }
    let mut out = slots.items;
    out.sort_by_key(|time| Reverse(time.count));
    out
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GateTally {
    pub gate: &'static str,
    pub calls: usize,
    pub ms: f64,
    pub p50: f64,
    pub p95: f64,
    pub after_check: usize,
    pub after_check_ms: f64,
}

/// The label the hook gives a check call.
const CHECK_LABEL: &str = "overbridge check";

/// The index of the first character at or after from that keep rejects.
fn skip_while(text: &[char], from: usize, keep: impl Fn(char) -> bool) -> usize {
    from + text.iter().skip(from).take_while(|ch| keep(**ch)).count()
}

/// The regex (?:\s+-\S+(?:\s+\S+)?)*\s+WORD(?![\w-]) from the index from: the flags git may take before its subcommand.
fn after_git(text: &[char], from: usize, word: &[char]) -> bool {
    let first = skip_while(text, from, char::is_whitespace);
    if first == from {
        return false;
    }
    let rest = text.get(first..).unwrap_or_default();
    if rest.starts_with(word) {
        let next = rest.get(word.len()).copied();
        if next.is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')) {
            return true;
        }
    }
    if rest.first() != Some(&'-') {
        return false;
    }
    let flag_end = skip_while(text, first + 1, |ch| !ch.is_whitespace());
    if flag_end <= first + 1 {
        return false;
    }
    if after_git(text, flag_end, word) {
        return true;
    }
    let arg_start = skip_while(text, flag_end, char::is_whitespace);
    let arg_end = skip_while(text, arg_start, |ch| !ch.is_whitespace());
    arg_start > flag_end && arg_end > arg_start && after_git(text, arg_end, word)
}

/// The regex (?:^|[\s;&|(])git FLAGS \s+WORD(?![\w-]): a call a hook may run on, bare or inside a chain.
fn runs_git(command: &str, word: &str) -> bool {
    let text: Vec<char> = command.chars().collect();
    let word: Vec<char> = word.chars().collect();
    (0..text.len()).any(|idx| {
        let before = idx.checked_sub(1).and_then(|path| text.get(path));
        let boundary = before.is_none_or(|path| path.is_whitespace() || ";&|(".contains(*path));
        boundary
            && text
                .get(idx..)
                .is_some_and(|time| time.starts_with(&['g', 'i', 't']))
            && after_git(&text, idx + 3, &word)
    })
}

/// Bash calls that commit or push (alone or chained), with the time of those that came after a passing check in their turn.
#[must_use]
pub(crate) fn gate_tallies(rows: &[&CallRow]) -> Vec<GateTally> {
    let bash = bash_of(rows);
    let follows_check = |rec: &CallRow| {
        bash.iter().any(|check| {
            check.ws == rec.ws
                && check.turn == rec.turn
                && check.label == CHECK_LABEL
                && !check.failed
                && check.end <= rec.start
        })
    };
    let mut out: Vec<GateTally> = Vec::new();
    for (gate, word) in [("git commit", "commit"), ("git push", "push")] {
        let list: Vec<&CallRow> = bash
            .iter()
            .copied()
            .filter(|rec| runs_git(rec.pattern.as_deref().unwrap_or(&rec.label), word))
            .collect();
        if list.is_empty() {
            continue;
        }
        let data = durations(&list);
        let followers: Vec<&CallRow> = list
            .iter()
            .copied()
            .filter(|rec| follows_check(rec))
            .collect();
        out.push(GateTally {
            gate,
            calls: list.len(),
            ms: total(data.iter().copied()),
            p50: quantile(&data, 0.5),
            p95: quantile(&data, 0.95),
            after_check: followers.len(),
            after_check_ms: sum(&followers, |rec| rec.end - rec.start),
        });
    }
    out.sort_by(|left, second| second.ms.total_cmp(&left.ms));
    out
}

#[derive(Debug, Clone)]
pub(crate) struct ScriptTally {
    pub interp: String,
    pub calls: usize,
    pub workspaces: usize,
    pub json: usize,
    pub json_rewrites: usize,
    pub json_reads: usize,
    pub writes: usize,
    pub unprofiled: usize,
    pub failed: usize,
    pub ms: f64,
    pub p50: f64,
    pub p95: f64,
    pub imports: Vec<(String, usize)>,
}

/// The regex ^(?:python[\d.]*|node|bun|deno|ruby|perl)$ of the interpreters.
fn is_interpreter(string: &str) -> bool {
    string
        .strip_prefix("python")
        .is_some_and(|rest| rest.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
        || matches!(string, "node" | "bun" | "deno" | "ruby" | "perl")
}

/// The five imports seen in most calls, first seen first among equals.
fn top_imports(list: &[&CallRow]) -> Vec<(String, usize)> {
    let mut imports: Vec<(String, usize)> = Vec::new();
    for name in list
        .iter()
        .filter_map(|rec| rec.script.as_ref())
        .flat_map(|string| &string.imports)
    {
        if let Some(seen) = imports.iter_mut().find(|(size, _)| size == name) {
            seen.1 += 1;
        } else {
            imports.push((name.clone(), 1));
        }
    }
    imports.sort_by_key(|idx| Reverse(idx.1));
    imports.truncate(5);
    imports
}

fn script_tally(interp: String, list: &[&CallRow]) -> ScriptTally {
    let data = durations(list);
    let json: Vec<&Script> = list
        .iter()
        .filter_map(|rec| {
            rec.script
                .as_ref()
                .filter(|string| string.json == Some(true))
        })
        .collect();
    let mut workspaces: Vec<&str> = list.iter().map(|rec| rec.ws.as_str()).collect();
    workspaces.sort_unstable();
    workspaces.dedup();
    ScriptTally {
        interp,
        calls: list.len(),
        workspaces: workspaces.len(),
        json: json.len(),
        json_rewrites: json.iter().filter(|string| string.writes > 0.0).count(),
        json_reads: json.iter().filter(|string| string.writes == 0.0).count(),
        writes: list
            .iter()
            .filter(|rec| {
                rec.script
                    .as_ref()
                    .is_some_and(|string| string.writes > 0.0)
            })
            .count(),
        unprofiled: list
            .iter()
            .filter(|rec| rec.script.as_ref().is_none_or(|string| string.bytes == 0.0))
            .count(),
        failed: list.iter().filter(|rec| rec.failed).count(),
        ms: total(data.iter().copied()),
        p50: quantile(&data, 0.5),
        p95: quantile(&data, 0.95),
        imports: top_imports(list),
    }
}

/// Interpreter calls grouped by interpreter: how many handle JSON, how many rewrite files, from the script profile the hook records.
#[must_use]
pub(crate) fn script_tallies(rows: &[&CallRow]) -> Vec<ScriptTally> {
    let interpreted = rows
        .iter()
        .copied()
        .filter(|rec| rec.tool == "Bash")
        .filter_map(|rec| {
            let interp = rec
                .script
                .as_ref()
                .map(|string| string.interp.clone())
                .or_else(|| is_interpreter(&rec.label).then(|| rec.label.clone()))?;
            Some((interp, rec))
        });
    let mut out: Vec<ScriptTally> = group(interpreted)
        .into_iter()
        .map(|(interp, list)| script_tally(interp, &list))
        .collect();
    out.sort_by_key(|time| Reverse(time.calls));
    out
}

fn list_json<Kind>(list: &[Kind], file: impl Fn(&Kind) -> Value) -> Value {
    Value::Array(list.iter().map(file).collect())
}

fn script_json(time: &ScriptTally) -> Value {
    obj(vec![
        ("interp", Value::String(time.interp.clone())),
        ("calls", count(time.calls)),
        ("workspaces", count(time.workspaces)),
        ("json", count(time.json)),
        ("jsonRewrites", count(time.json_rewrites)),
        ("jsonReads", count(time.json_reads)),
        ("writes", count(time.writes)),
        ("unprofiled", count(time.unprofiled)),
        ("failed", count(time.failed)),
        ("ms", num(time.ms)),
        ("p50", num(time.p50)),
        ("p95", num(time.p95)),
        (
            "imports",
            Value::Array(
                time.imports
                    .iter()
                    .map(|(name, kind)| {
                        Value::Array(vec![Value::String(name.clone()), count(*kind)])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// The data of one view, for --json.
#[must_use]
pub(crate) fn call_view_json(view: &str, rows: &[&CallRow]) -> Value {
    match view {
        "patterns" => list_json(&pattern_tallies(rows), PatternTally::to_json),
        "output" => list_json(&output_tallies(rows), |time| {
            obj(vec![
                ("key", Value::String(time.key.clone())),
                ("count", count(time.count)),
                ("chars", num(time.chars)),
                ("tokens", num(time.tokens)),
                ("max", num(time.max)),
            ])
        }),
        "retries" => list_json(&retry_tallies(rows), |time| {
            obj(vec![
                ("label", Value::String(time.label.clone())),
                ("calls", count(time.calls)),
                ("failed", count(time.failed)),
                ("same", count(time.same)),
                ("tweaked", count(time.tweaked)),
                ("other", count(time.other)),
                ("last", count(time.last)),
            ])
        }),
        "repl" => {
            let time = repl_tally(rows);
            obj(vec![
                ("replCalls", count(time.repl_calls)),
                ("replMs", num(time.repl_ms)),
                ("bashCalls", count(time.bash_calls)),
                ("innerBash", count(time.inner_bash)),
                ("innerMs", num(time.inner_ms)),
                ("top", list_json(&time.top, PatternTally::to_json)),
                ("maxInner", count(time.max_inner)),
            ])
        }
        "chains" => list_json(&chain_tallies(rows, 3), |time| {
            obj(vec![
                ("pattern", Value::String(time.pattern.clone())),
                ("runs", count(time.runs)),
                ("calls", count(time.calls)),
                ("max", count(time.max)),
                ("ms", num(time.ms)),
            ])
        }),
        "failures" => list_json(&failure_tallies(rows), |time| {
            obj(vec![
                ("label", Value::String(time.label.clone())),
                ("fail", Value::String(time.fail.clone())),
                ("count", count(time.count)),
            ])
        }),
        "scripts" => list_json(&script_tallies(rows), script_json),
        _ => list_json(&gate_tallies(rows), |time| {
            obj(vec![
                ("gate", Value::String(time.gate.to_owned())),
                ("calls", count(time.calls)),
                ("ms", num(time.ms)),
                ("p50", num(time.p50)),
                ("p95", num(time.p95)),
                ("afterCheck", count(time.after_check)),
                ("afterCheckMs", num(time.after_check_ms)),
            ])
        }),
    }
}

/// Twelve seconds from ten seconds on, 3.4s below.
pub(crate) fn secs(ms: f64) -> String {
    if ms >= 10_000.0 {
        format!("{}s", js_str(round_js(ms / 1000.0)))
    } else {
        format!("{}s", to_fixed(ms / 1000.0, 1))
    }
}

fn kilo(tokens: f64) -> String {
    if tokens >= 10_000.0 {
        format!("{}k", js_str(round_js(tokens / 1000.0)))
    } else {
        js_str(tokens)
    }
}

fn clip(string: &str) -> String {
    if string.encode_utf16().count() > 90 {
        let head: String = string.chars().take(89).collect();
        format!("{head}…")
    } else {
        string.to_owned()
    }
}

fn col(value: usize, width: usize) -> String {
    pad_start(&value.to_string(), width)
}

fn secs_col(ms: f64, width: usize) -> String {
    pad_start(&secs(ms), width)
}

fn rows_or(lines: Vec<String>, empty: &str) -> Vec<String> {
    if lines.is_empty() {
        vec![empty.to_owned()]
    } else {
        lines
    }
}

fn pattern_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let bash = rows.iter().filter(|rec| rec.tool == "Bash").count();
    let known = rows
        .iter()
        .filter(|rec| rec.tool == "Bash" && rec.pattern.is_some())
        .count();
    let mut out = vec![
        format!(
            "Bash calls by pattern ({known} of {bash} calls have a pattern; the rest are grouped by label)"
        ),
        "  calls   total    p50    p95  fail  repl  pattern".to_owned(),
    ];
    out.extend(pattern_tallies(rows).iter().take(limit).map(|time| {
        format!(
            "  {} {} {} {} {} {}  {}",
            col(time.count, 5),
            secs_col(time.ms, 7),
            secs_col(time.p50, 6),
            secs_col(time.p95, 6),
            col(time.failed, 5),
            col(time.in_repl, 5),
            clip(&time.pattern)
        )
    }));
    out
}

fn output_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "what came back to context, approximate tokens (calls with a recorded size only)"
            .to_owned(),
        "  calls  tokens    max chars  call".to_owned(),
    ];
    out.extend(output_tallies(rows).iter().take(limit).map(|time| {
        format!(
            "  {} {} {}  {}",
            col(time.count, 5),
            pad_start(&kilo(time.tokens), 7),
            pad_start(&kilo(time.max), 10),
            clip(&time.key)
        )
    }));
    out
}

fn retry_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "what followed a failed Bash call in the same turn".to_owned(),
        "  calls fail  same tweak other  last  program".to_owned(),
    ];
    let body = retry_tallies(rows)
        .iter()
        .take(limit)
        .map(|elem| {
            format!(
                "  {} {} {} {} {} {}  {}",
                col(elem.calls, 5),
                col(elem.failed, 4),
                col(elem.same, 5),
                col(elem.tweaked, 5),
                col(elem.other, 5),
                col(elem.last, 5),
                elem.label
            )
        })
        .collect();
    out.extend(rows_or(body, "  no failed Bash calls"));
    out
}

fn repl_lines(rows: &[&CallRow]) -> Vec<String> {
    let time = repl_tally(rows);
    let share = if time.bash_calls > 0 {
        #[expect(clippy::cast_precision_loss, reason = "call counts are far below 2^53")]
        let pct = 100.0 * time.inner_bash as f64 / time.bash_calls as f64;
        js_str(round_js(pct))
    } else {
        "0".to_owned()
    };
    let mut out = vec![
        format!(
            "REPL calls {} ({}); Bash calls {}, of which {} ({share}%) ran inside a REPL call ({}), most in one call {}",
            time.repl_calls,
            secs(time.repl_ms),
            time.bash_calls,
            time.inner_bash,
            secs(time.inner_ms),
            time.max_inner
        ),
        "  calls   total  pattern of the Bash calls made inside REPL".to_owned(),
    ];
    out.extend(time.top.iter().map(|elem| {
        format!(
            "  {} {}  {}",
            col(elem.count, 5),
            secs_col(elem.ms, 7),
            clip(&elem.pattern)
        )
    }));
    out
}

fn chain_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "runs of 3+ Bash calls with the same pattern in one turn: candidates for one call"
            .to_owned(),
        "  runs calls  max   total  pattern".to_owned(),
    ];
    let body = chain_tallies(rows, 3)
        .iter()
        .take(limit)
        .map(|elem| {
            format!(
                "  {} {} {} {}  {}",
                col(elem.runs, 4),
                col(elem.calls, 5),
                col(elem.max, 4),
                secs_col(elem.ms, 7),
                clip(&elem.pattern)
            )
        })
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

fn failure_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "failed calls by program and class".to_owned(),
        "  count  program / class".to_owned(),
    ];
    let body = failure_tallies(rows)
        .iter()
        .take(limit)
        .map(|elem| format!("  {}  {}: {}", col(elem.count, 5), elem.label, elem.fail))
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

fn script_line(elem: &ScriptTally) -> String {
    let imports = if elem.imports.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = elem
            .imports
            .iter()
            .map(|(size, kind)| format!("{size} {kind}"))
            .collect();
        format!(": {}", list.join(", "))
    };
    format!(
        "  {} {} {} {} {} {} {} {} {} {}  {}{imports}",
        col(elem.calls, 5),
        col(elem.workspaces, 4),
        col(elem.json, 5),
        col(elem.json_rewrites, 7),
        col(elem.json_reads, 6),
        col(elem.writes, 5),
        col(elem.unprofiled, 6),
        col(elem.failed, 5),
        secs_col(elem.p50, 6),
        secs_col(elem.p95, 6),
        elem.interp
    )
}

fn script_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "interpreter calls: how many handle JSON and how many of those rewrite files (from the script profile, never the script)".to_owned(),
        "  calls   ws  json rewrite  reads write noprof  fail    p50    p95  interpreter: imports".to_owned(),
    ];
    let body = script_tallies(rows)
        .iter()
        .take(limit)
        .map(script_line)
        .collect();
    out.extend(rows_or(body, "  no interpreter calls"));
    out
}

fn gate_lines(rows: &[&CallRow]) -> Vec<String> {
    let mut out = vec![
        "Bash calls that commit or push, alone or in a chain; a chained call counts under each (whole-call time; a hook's share is not separable; after check ignores edits since the check)".to_owned(),
        "  calls   total    p50    p95  after check  time after  call".to_owned(),
    ];
    let body = gate_tallies(rows)
        .iter()
        .map(|time| {
            format!(
                "  {} {} {} {} {} {}  {}",
                col(time.calls, 5),
                secs_col(time.ms, 7),
                secs_col(time.p50, 6),
                secs_col(time.p95, 6),
                col(time.after_check, 12),
                secs_col(time.after_check_ms, 10),
                time.gate
            )
        })
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

/// The text of one view, at most limit rows.
#[must_use]
pub(crate) fn call_lines(view: &str, rows: &[&CallRow], limit: usize) -> Vec<String> {
    if rows.is_empty() {
        return vec!["no calls recorded yet".to_owned()];
    }
    match view {
        "patterns" => pattern_lines(rows, limit),
        "output" => output_lines(rows, limit),
        "retries" => retry_lines(rows, limit),
        "repl" => repl_lines(rows),
        "chains" => chain_lines(rows, limit),
        "failures" => failure_lines(rows, limit),
        "scripts" => script_lines(rows, limit),
        _ => gate_lines(rows),
    }
}
