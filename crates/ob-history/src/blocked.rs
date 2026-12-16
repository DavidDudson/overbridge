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
pub struct Blocked {
    ms: f64,
    queue_ms: f64,
    ci_ms: f64,
    user_ms: f64,
}

/// A character that makes a word in a regular expression: letter, digit or underscore.
fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Every end of a whole-word `phrase` in `s` (a `\b` on both sides), as a byte offset.
fn phrase_ends(s: &str, phrase: &str) -> Vec<usize> {
    s.match_indices(phrase)
        .filter_map(|(at, found)| {
            let end = at + found.len();
            let before = s.get(..at).and_then(|h| h.chars().next_back());
            let after = s.get(end..).and_then(|t| t.chars().next());
            (!before.is_some_and(word_char) && !after.is_some_and(word_char)).then_some(end)
        })
        .collect()
}

/// The pattern `\bci wait\b|\bpr checks\b.*--watch|\brun watch\b`: an `overbridge ci wait`, a `gh pr checks --watch` or a `gh run watch`.
fn ci_wait(s: &str) -> bool {
    if !phrase_ends(s, "ci wait").is_empty() || !phrase_ends(s, "run watch").is_empty() {
        return true;
    }
    phrase_ends(s, "pr checks").into_iter().any(|end| {
        s.get(end..).is_some_and(|rest| {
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
        .filter_map(|r| match r {
            Record::Claude(c) => Some(c),
            _ => None,
        })
        .collect();
    claude.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut open: HashMap<&str, (f64, &str)> = HashMap::new();
    let mut turn_start: Option<f64> = None;
    let mut notified: Option<f64> = None;
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let mut out: Vec<(f64, f64)> = Vec::new();
    for c in claude {
        match c.event.as_str() {
            "SessionStart" | "SessionEnd" => {
                turn_start = None;
                notified = None;
                open.clear();
            }
            "UserPromptSubmit" => {
                turn_start = Some(c.at);
                notified = None;
                cur.clear();
                open.clear();
            }
            "PreToolUse" => {
                if let Some(id) = c.id.as_deref().filter(|i| !i.is_empty())
                    && turn_start.is_some()
                {
                    open.insert(id, (c.at, c.tool.as_deref().unwrap_or("?")));
                }
            }
            "Notification" => {
                let blocking = c
                    .ntype
                    .as_deref()
                    .is_none_or(|t| BLOCKING_NOTICES.contains(&t));
                if turn_start.is_some() && notified.is_none() && blocking {
                    notified = Some(c.at);
                }
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let Some(id) = c.id.as_deref().filter(|i| !i.is_empty()) else {
                    continue;
                };
                let Some((began, tool)) = open.remove(id) else {
                    continue;
                };
                if QUESTION_TOOLS.contains(&tool) {
                    cur.push((began, c.at));
                    notified = None;
                    continue;
                }
                if let Some(raised) = notified.filter(|n| *n >= began) {
                    cur.push((raised, c.at));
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

fn overlap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

/// Each finished Bash call of one workspace with the time it spent blocked. A call that never waited is left out. A check record and a
/// prompt each belong to one call: a record goes to the first call it ended inside, a wait to the call it overlaps most (the earlier on a tie).
#[must_use]
pub fn calls(ws: &str, records: &[Record]) -> Vec<Blocked> {
    let rows: Vec<_> = call_rows(ws, records)
        .into_iter()
        .filter(|r| r.tool == "Bash")
        .collect();
    let mut user: HashMap<&str, f64> = HashMap::new();
    let mut queue: HashMap<&str, f64> = HashMap::new();
    for w in waits(records) {
        let mut best: Option<(f64, f64, &str)> = None;
        for r in &rows {
            let o = overlap((r.start, r.end), w);
            if o > 0.0
                && best
                    .is_none_or(|(bo, bs, _)| o > bo || (o.total_cmp(&bo).is_eq() && r.start < bs))
            {
                best = Some((o, r.start, r.id.as_str()));
            }
        }
        if let Some((o, _, id)) = best {
            *user.entry(id).or_insert(0.0) += o;
        }
    }
    for r in records {
        let Record::Check(c) = r else { continue };
        let owner = rows
            .iter()
            .find(|r| r.label == CHECK_LABEL && r.start <= c.at && c.at <= r.end);
        if let Some(owner) = owner {
            *queue.entry(owner.id.as_str()).or_insert(0.0) += c.queued_ms;
        }
    }
    rows.iter()
        .filter_map(|r| {
            let ms = r.end - r.start;
            let user_ms = user.get(r.id.as_str()).copied().unwrap_or(0.0).min(ms);
            let ci_ms = if ci_wait(r.pattern.as_deref().unwrap_or(&r.label)) {
                ms - user_ms
            } else {
                0.0
            };
            let queue_ms = queue
                .get(r.id.as_str())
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
        ("queue", |c| c.queue_ms),
        ("ci", |c| c.ci_ms),
        ("user", |c| c.user_ms),
    ];
    let mut out: Vec<Tally> = kinds
        .iter()
        .filter_map(|(blocker, pick)| {
            let hit: Vec<&Blocked> = calls.iter().filter(|c| pick(c) > 0.0).collect();
            if hit.is_empty() {
                return None;
            }
            let mut d: Vec<f64> = hit.iter().map(|c| pick(c)).collect();
            d.sort_by(f64::total_cmp);
            Some(Tally {
                blocker,
                calls: u32::try_from(hit.len()).map_or_else(|_| f64::from(u32::MAX), f64::from),
                blocked_ms: d.iter().fold(0.0, |s, x| s + x),
                call_ms: hit.iter().fold(0.0, |s, c| s + c.ms),
                p50: percentile(&d, 50.0).unwrap_or(0.0),
                p95: percentile(&d, 95.0).unwrap_or(0.0),
            })
        })
        .collect();
    out.sort_by(|a, b| b.blocked_ms.total_cmp(&a.blocked_ms));
    out
}

/// The tallies as the JSON the TypeScript command prints.
#[must_use]
pub fn to_json(calls: &[Blocked]) -> Value {
    Value::Array(
        tallies(calls)
            .iter()
            .map(|t| {
                let mut m = Map::new();
                m.insert("blocker".to_owned(), Value::String(t.blocker.to_owned()));
                m.insert("calls".to_owned(), num(t.calls));
                m.insert("blockedMs".to_owned(), num(t.blocked_ms));
                m.insert("callMs".to_owned(), num(t.call_ms));
                m.insert("p50".to_owned(), num(t.p50));
                m.insert("p95".to_owned(), num(t.p95));
                Value::Object(m)
            })
            .collect(),
    )
}

/// `--by blocked` as text.
#[must_use]
pub fn lines(calls: &[Blocked]) -> Vec<String> {
    let all = tallies(calls);
    let mut out = vec![
        "Bash calls by what they waited on: the check queue, CI (ci wait, --watch) or the user (a prompt raised during the call)".to_owned(),
        "  calls  blocked  of call time    p50    p95  blocked on".to_owned(),
    ];
    if all.is_empty() {
        out.push("  none".to_owned());
    }
    for t in &all {
        out.push(format!(
            "  {} {} {} {} {}  {}",
            pad_start(&js_str(t.calls), 5),
            pad_start(&secs(t.blocked_ms), 8),
            pad_start(&secs(t.call_ms), 12),
            pad_start(&secs(t.p50), 6),
            pad_start(&secs(t.p95), 6),
            t.blocker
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
