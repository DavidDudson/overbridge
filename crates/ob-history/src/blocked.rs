//! What each Bash call waited on rather than worked on: the check queue, CI and the user (`src/blocked-stats.ts`).

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::call_views::{call_rows, secs};
use crate::jobs::percentile;
use crate::num::{js_str, num};
use crate::record::{Claude, Record};
use crate::report::pad_start;
use crate::stages::{BLOCKING_NOTICES, QUESTION_TOOLS};

/// The label of a call that runs the check queue.
const CHECK_LABEL: &str = "overbridge check";

/// A Bash call with the time it spent blocked, by kind.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Blocked {
    ms: f64,
    queue_ms: f64,
    ci_ms: f64,
    user_ms: f64,
}

/// A character that makes a word in a regular expression: letter, digit or underscore.
const fn word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Every end of a whole-word `phrase` in `s` (a `\b` on both sides), as a byte offset.
fn phrase_ends(string: &str, phrase: &str) -> Vec<usize> {
    string
        .match_indices(phrase)
        .filter_map(|(at, found)| {
            let end = at.saturating_add(found.len());
            let before = string.get(..at).and_then(|hours| hours.chars().next_back());
            let after = string.get(end..).and_then(|item| item.chars().next());
            (!before.is_some_and(word_char) && !after.is_some_and(word_char)).then_some(end)
        })
        .collect()
}

/// The pattern `\bci wait\b|\bpr checks\b.*--watch|\brun watch\b`: an `overbridge ci wait`, a `gh pr checks --watch` or a `gh run watch`.
fn ci_wait(string: &str) -> bool {
    if !phrase_ends(string, "ci wait").is_empty() || !phrase_ends(string, "run watch").is_empty() {
        return true;
    }
    phrase_ends(string, "pr checks").into_iter().any(|end| {
        string.get(end..).is_some_and(|rest| {
            let line = rest
                .split(['\n', '\r', '\u{2028}', '\u{2029}'])
                .next()
                .unwrap_or_default();
            line.contains("--watch")
        })
    })
}

/// The permission and question waits of finished turns, as (start, end): a prompt raised during a call, and the whole of a question call.
fn waits(records: &[Record]) -> Vec<(f64, f64)> {
    let mut claude: Vec<&Claude> = records
        .iter()
        .filter_map(|row| {
            if let Record::Claude(ch) = row {
                Some(ch)
            } else {
                None
            }
        })
        .collect();
    claude.sort_by(|first, second| first.at.total_cmp(&second.at));
    let mut open: HashMap<&str, (f64, &str)> = HashMap::new();
    let mut turn_start: Option<f64> = None;
    let mut notified: Option<f64> = None;
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let mut out: Vec<(f64, f64)> = Vec::new();
    for ch in claude {
        match ch.event.as_str() {
            "SessionStart" | "SessionEnd" => {
                turn_start = None;
                notified = None;
                open.clear();
            }
            "UserPromptSubmit" => {
                turn_start = Some(ch.at);
                notified = None;
                cur.clear();
                open.clear();
            }
            "PreToolUse" => {
                if let Some(id) = ch.id.as_deref().filter(|idx| !idx.is_empty())
                    && turn_start.is_some()
                {
                    open.insert(id, (ch.at, ch.tool.as_deref().unwrap_or("?")));
                }
            }
            "Notification" => {
                let blocking = ch
                    .ntype
                    .as_deref()
                    .is_none_or(|item| BLOCKING_NOTICES.contains(&item));
                if turn_start.is_some() && notified.is_none() && blocking {
                    notified = Some(ch.at);
                }
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let Some(id) = ch.id.as_deref().filter(|idx| !idx.is_empty()) else {
                    continue;
                };
                let Some((began, tool)) = open.remove(id) else {
                    continue;
                };
                if QUESTION_TOOLS.contains(&tool) {
                    cur.push((began, ch.at));
                    notified = None;
                    continue;
                }
                if let Some(raised) = notified.filter(|count| *count >= began) {
                    cur.push((raised, ch.at));
                }
                notified = None;
            }
            "Stop" => {
                if turn_start.is_some() {
                    out.append(&mut cur);
                }
                turn_start = None;
                notified = None;
                open.clear();
            }
            _ => {}
        }
    }
    out
}

fn overlap(first: (f64, f64), second: (f64, f64)) -> f64 {
    (first.1.min(second.1) - first.0.max(second.0)).max(0.0)
}

/// Each finished Bash call of one workspace with the time it spent blocked.
///
/// A call that never waited is left out. A check record and a
/// prompt each belong to one call: a record goes to the first call it ended inside, a wait to the call it overlaps most (the earlier on a tie).
#[must_use]
pub(crate) fn calls(ws: &str, records: &[Record]) -> Vec<Blocked> {
    let rows: Vec<_> = call_rows(ws, records)
        .into_iter()
        .filter(|row| row.tool == "Bash")
        .collect();
    let mut user: HashMap<&str, f64> = HashMap::new();
    let mut queue: HashMap<&str, f64> = HashMap::new();
    for weight in waits(records) {
        let mut best: Option<(f64, f64, &str)> = None;
        for row in &rows {
            let opts = overlap((row.start, row.end), weight);
            if opts > 0.0
                && best.is_none_or(|(bo, bs, _)| {
                    opts > bo || (opts.total_cmp(&bo).is_eq() && row.start < bs)
                })
            {
                best = Some((opts, row.start, row.id.as_str()));
            }
        }
        if let Some((opts, _, id)) = best {
            *user.entry(id).or_insert(0.0) += opts;
        }
    }
    for row in records {
        let Record::Check(ch) = row else { continue };
        let owner = rows
            .iter()
            .find(|row| row.label == CHECK_LABEL && row.start <= ch.at && ch.at <= row.end);
        if let Some(owner) = owner {
            *queue.entry(owner.id.as_str()).or_insert(0.0) += ch.queued_ms;
        }
    }
    rows.iter()
        .filter_map(|row| {
            let ms = row.end - row.start;
            let user_ms = user.get(row.id.as_str()).copied().unwrap_or(0.0).min(ms);
            let ci_ms = if ci_wait(row.pattern.as_deref().unwrap_or(&row.label)) {
                ms - user_ms
            } else {
                0.0
            };
            let queue_ms = queue
                .get(row.id.as_str())
                .copied()
                .unwrap_or(0.0)
                .min(ms - user_ms);
            (queue_ms + ci_ms + user_ms > 0.0).then_some(Blocked {
                ms,
                queue_ms,
                ci_ms,
                user_ms,
            })
        })
        .collect()
}

/// Blocked time of one kind, across the calls that had any.
struct Tally {
    blocker: &'static str,
    calls: f64,
    blocked_ms: f64,
    call_ms: f64,
    p50: f64,
    p95: f64,
}

/// Blocked time per kind, largest first.
fn tallies(calls: &[Blocked]) -> Vec<Tally> {
    type Pick = fn(&Blocked) -> f64;
    let kinds: [(&str, Pick); 3] = [
        ("queue", |ch| ch.queue_ms),
        ("ci", |ch| ch.ci_ms),
        ("user", |ch| ch.user_ms),
    ];
    let mut out: Vec<Tally> = kinds
        .iter()
        .filter_map(|(blocker, pick)| {
            let hit: Vec<&Blocked> = calls.iter().filter(|ch| pick(ch) > 0.0).collect();
            if hit.is_empty() {
                return None;
            }
            let mut data: Vec<f64> = hit.iter().map(|ch| pick(ch)).collect();
            data.sort_by(f64::total_cmp);
            Some(Tally {
                blocker,
                calls: u32::try_from(hit.len()).map_or_else(|_| f64::from(u32::MAX), f64::from),
                blocked_ms: data.iter().fold(0.0, |string, elem| string + elem),
                call_ms: hit.iter().fold(0.0, |string, ch| string + ch.ms),
                p50: percentile(&data, 50.0).unwrap_or(0.0),
                p95: percentile(&data, 95.0).unwrap_or(0.0),
            })
        })
        .collect();
    out.sort_by(|first, second| second.blocked_ms.total_cmp(&first.blocked_ms));
    out
}

/// The tallies as the JSON the TypeScript command prints.
#[must_use]
pub(crate) fn to_json(calls: &[Blocked]) -> Value {
    Value::Array(
        tallies(calls)
            .iter()
            .map(|item| {
                let mut meta = Map::new();
                meta.insert("blocker".to_owned(), Value::String(item.blocker.to_owned()));
                meta.insert("calls".to_owned(), num(item.calls));
                meta.insert("blockedMs".to_owned(), num(item.blocked_ms));
                meta.insert("callMs".to_owned(), num(item.call_ms));
                meta.insert("p50".to_owned(), num(item.p50));
                meta.insert("p95".to_owned(), num(item.p95));
                Value::Object(meta)
            })
            .collect(),
    )
}

/// `--by blocked` as text.
#[must_use]
pub(crate) fn lines(calls: &[Blocked]) -> Vec<String> {
    let all = tallies(calls);
    let mut out = vec![
        "Bash calls by what they waited on: the check queue, CI (ci wait, --watch) or the user (a prompt raised during the call)".to_owned(),
        "  calls  blocked  of call time    p50    p95  blocked on".to_owned(),
    ];
    if all.is_empty() {
        out.push("  none".to_owned());
    }
    for item in &all {
        out.push(format!(
            "  {} {} {} {} {}  {}",
            pad_start(&js_str(item.calls), 5),
            pad_start(&secs(item.blocked_ms), 8),
            pad_start(&secs(item.call_ms), 12),
            pad_start(&secs(item.p50), 6),
            pad_start(&secs(item.p95), 6),
            item.blocker
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::ci_wait;

    #[test]
    fn the_ci_pattern_needs_whole_words_on_one_line() {
        let cases = [
            ("overbridge ci wait 12", true),
            ("gh pr checks 12 --watch", true),
            ("gh run watch 9", true),
            ("gh pr checks 12", false),
            ("gh pr checks 12\n--watch", false),
            ("abci wait", false),
            ("ci waiting", false),
            ("rerun watch", false),
        ];
        for (text, want) in cases {
            assert_eq!(ci_wait(text), want, "{text}");
        }
    }
}
