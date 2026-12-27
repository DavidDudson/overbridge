//! The TUI turns pane and the `turns` view share this, so they cannot disagree.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::category::{Category, Counted, Facts, classify};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnFile {
    pub repo: String,
    pub path: String,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingTurn {
    pub at: u64,
    pub ended_at: Option<u64>,
    /// The ring has its end trees.
    pub ended: bool,
    pub prompt: Option<String>,
    pub files: Vec<TurnFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordKind {
    /// A tool call about to run; `label` names a Bash program or skill.
    Tool {
        tool: String,
        label: Option<String>,
    },
    Check {
        failed: bool,
    },
    /// Context is input plus both caches.
    Usage {
        context: u64,
        output: u64,
    },
    /// `added` is negative after a compaction.
    Context {
        added: Option<i64>,
        after: u64,
    },
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub at: u64,
    pub kind: RecordKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnEntry {
    pub at: u64,
    pub ended_at: Option<u64>,
    pub running: bool,
    pub prompt: String,
    pub duration_ms: u64,
    pub calls: u64,
    /// Most used first.
    pub tools: Vec<(String, u64)>,
    pub checks: u64,
    pub failed_checks: u64,
    pub category: Category,
    pub labels: Vec<String>,
    /// Context plus output, and output alone; unset with no usage record.
    pub tokens: Option<u64>,
    pub output: Option<u64>,
    /// Unset with no context record.
    pub context_added: Option<i64>,
    pub context_after: Option<u64>,
    pub files: Vec<TurnFile>,
    pub added: u64,
    pub deleted: u64,
    /// Holds more than half of the change.
    pub repo: Option<String>,
    pub repos: Vec<String>,
}

impl TurnEntry {
    #[must_use]
    pub const fn counted(&self) -> Counted {
        Counted {
            category: self.category,
            duration_ms: self.duration_ms,
            tokens: self.tokens,
            output: self.output,
        }
    }
}

/// By changed lines, or files when no line counts.
#[must_use]
pub fn dominant_repo(files: &[TurnFile]) -> Option<String> {
    let mut weights: Vec<(&str, u64)> = Vec::new();

    for file in files {
        let weight = file.added.saturating_add(file.deleted).saturating_add(1);

        match weights.iter_mut().find(|(repo, _)| *repo == file.repo) {
            Some((_, sum)) => *sum = sum.saturating_add(weight),
            None => weights.push((&file.repo, weight)),
        }
    }

    let total: u64 = weights.iter().map(|(_, weight)| weight).sum();
    let mut sorted = weights;

    sorted.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    sorted
        .first()
        .filter(|(_, weight)| weight.saturating_mul(2) > total)
        .map(|(repo, _)| (*repo).to_owned())
}

/// The last turn started by then, as the hook stamps records before writing the turn's end.
fn turn_of(ring: &[RingTurn], at: u64) -> Option<usize> {
    ring.iter().rposition(|turn| turn.at <= at)
}

#[derive(Debug, Clone, Default)]
struct AtStop {
    /// (context, output) per record.
    usage: Vec<(u64, u64)>,
    context_added: Option<i64>,
    context_after: Option<u64>,
}

fn at_stop_by_turn(ring: &[RingTurn], records: &[Record]) -> Vec<AtStop> {
    let mut out: Vec<AtStop> = vec![AtStop::default(); ring.len()];

    for record in records {
        let Some(slot) = turn_of(ring, record.at).and_then(|index| out.get_mut(index)) else {
            continue;
        };

        match record.kind {
            RecordKind::Usage { context, output } => slot.usage.push((context, output)),
            RecordKind::Context { added, after } => {
                if let Some(grew) = added {
                    slot.context_added = Some(slot.context_added.unwrap_or(0).saturating_add(grew));
                }

                slot.context_after = Some(after);
            }
            RecordKind::Tool { .. } | RecordKind::Check { .. } | RecordKind::Other => {}
        }
    }

    out
}

/// Newest first; `now` ends a running turn.
#[must_use]
pub fn entries_of(ring: &[RingTurn], records: &[Record], now: u64) -> Vec<TurnEntry> {
    let at_stop = at_stop_by_turn(ring, records);
    let mut entries: Vec<TurnEntry> = ring
        .iter()
        .enumerate()
        .map(|(index, turn)| {
            let next = ring
                .get(index.saturating_add(1))
                .map_or(now, |following| following.at);
            let running = !turn.ended && index.saturating_add(1) == ring.len();

            entry_of(
                turn,
                next,
                running,
                records,
                at_stop.get(index).cloned().unwrap_or_default(),
            )
        })
        .collect();

    entries.reverse();

    entries
}

fn entry_of(
    turn: &RingTurn,
    next: u64,
    running: bool,
    records: &[Record],
    at_stop: AtStop,
) -> TurnEntry {
    let usage = at_stop.usage;
    let end = turn.ended_at.unwrap_or(next);
    let mut tools: Vec<(String, u64)> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let (mut checks, mut failed_checks): (u64, u64) = (0, 0);

    for record in records
        .iter()
        .filter(|record| record.at >= turn.at && record.at <= end)
    {
        match &record.kind {
            RecordKind::Tool { tool, label } => {
                match tools.iter_mut().find(|(name, _)| name == tool) {
                    Some((_, calls)) => *calls = calls.saturating_add(1),
                    None => tools.push((tool.clone(), 1)),
                }

                if let Some(found) = label.as_ref().filter(|found| !found.is_empty())
                    && !labels.contains(found)
                {
                    labels.push(found.clone());
                }
            }
            RecordKind::Check { failed } => {
                checks = checks.saturating_add(1);
                failed_checks = failed_checks.saturating_add(u64::from(*failed));
            }
            RecordKind::Usage { .. } | RecordKind::Context { .. } | RecordKind::Other => {}
        }
    }

    tools.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    let prompt = turn
        .prompt
        .clone()
        .unwrap_or_else(|| "(no prompt recorded)".to_owned());
    let category = classify(&Facts {
        prompt: &prompt,
        tools: &tools,
        labels: &labels,
        checks,
        files: turn.files.len(),
    });
    let totals = (!usage.is_empty()).then(|| {
        (
            usage
                .iter()
                .map(|(context, output)| context.saturating_add(*output))
                .sum::<u64>(),
            usage.iter().map(|(_, output)| output).sum::<u64>(),
        )
    });
    let mut repos: Vec<String> = Vec::new();

    for file in &turn.files {
        if !repos.contains(&file.repo) {
            repos.push(file.repo.clone());
        }
    }

    TurnEntry {
        at: turn.at,
        ended_at: turn.ended_at,
        running,
        prompt,
        duration_ms: end.saturating_sub(turn.at),
        calls: tools.iter().map(|(_, calls)| calls).sum(),
        tools,
        checks,
        failed_checks,
        category,
        labels,
        tokens: totals.map(|(tokens, _)| tokens),
        output: totals.map(|(_, output)| output),
        context_added: at_stop.context_added,
        context_after: at_stop.context_after,
        added: turn.files.iter().map(|file| file.added).sum(),
        deleted: turn.files.iter().map(|file| file.deleted).sum(),
        repo: dominant_repo(&turn.files),
        repos,
        files: turn.files.clone(),
    }
}

/// 0 for negative or non-finite.
pub(crate) fn whole(value: f64) -> u64 {
    if value.is_finite() && value > 0.0 {
        format!("{:.0}", value.floor()).parse().unwrap_or(0)
    } else {
        0
    }
}

fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || matches!(letter, '_' | '@' | '.' | '-') {
                letter
            } else {
                '_'
            }
        })
        .collect()
}

#[must_use]
pub fn history_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("history")
        .join(format!("{}.jsonl", safe_name(ws)))
}

/// None for a value that is not a record.
#[must_use]
pub fn record_of(value: &Value) -> Option<Record> {
    let map = value.as_object()?;
    let at = whole(map.get("at")?.as_f64()?);
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .filter(|found| !found.is_empty())
    };
    let count = |key: &str| map.get(key).and_then(Value::as_f64).map_or(0, whole);
    let kind = match text("kind")? {
        "claude" if text("event") == Some("PreToolUse") && text("tool").is_some() => {
            RecordKind::Tool {
                tool: text("tool")?.to_owned(),
                label: text("label").map(str::to_owned),
            }
        }
        // exit 75: the check queue gave up, so the check neither passed nor failed
        "check" => RecordKind::Check {
            failed: ![Some(0.0), Some(75.0)].contains(&map.get("exit").and_then(Value::as_f64))
                && map.get("killed") != Some(&Value::Bool(true)),
        },
        "usage" => RecordKind::Usage {
            context: count("input")
                .saturating_add(count("cacheCreate"))
                .saturating_add(count("cacheRead")),
            output: count("output"),
        },
        "context" => RecordKind::Context {
            added: map.get("added").and_then(Value::as_i64),
            after: count("end"),
        },
        _ => RecordKind::Other,
    };

    Some(Record { at, kind })
}

/// At or after `since`; other lines are skipped.
#[must_use]
pub fn parse_records(text: &str, since: u64) -> Vec<Record> {
    text.lines()
        .filter_map(|line| record_of(&serde_json::from_str(line).ok()?))
        .filter(|record| record.at >= since)
        .collect()
}

/// A missing file holds none.
#[must_use]
pub fn read_records(meta: &Path, ws: &str, since: u64) -> Vec<Record> {
    std::fs::read_to_string(history_file(meta, ws))
        .map_or_else(|_| Vec::new(), |text| parse_records(&text, since))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn context_growth_is_summed_over_the_turn_its_records_belong_to() {
        let ring: Vec<RingTurn> = [(1_000, 2_000), (50_000, 60_000), (90_000, 95_000)]
            .into_iter()
            .map(|(at, ended)| RingTurn {
                at,
                ended_at: Some(ended),
                ended: true,
                prompt: None,
                files: Vec::new(),
            })
            .collect();
        let records = parse_records(
            r#"{"kind":"context","at":2001,"added":40,"end":100}
{"kind":"context","at":2002,"added":2,"end":102}
not json
{"kind":"context","at":60001,"added":-70,"end":32}
"#,
            0,
        );
        let got: Vec<(u64, Option<i64>, Option<u64>)> = entries_of(&ring, &records, 100_000)
            .iter()
            .map(|entry| (entry.at, entry.context_added, entry.context_after))
            .collect();

        assert_eq!(
            got,
            [
                (90_000, None, None),
                (50_000, Some(-70), Some(32)),
                (1_000, Some(42), Some(102)),
            ]
        );
    }

    #[test]
    fn a_check_the_queue_gave_up_on_is_not_a_failed_check() {
        let records = parse_records(
            r#"{"kind":"check","at":1,"exit":1}
{"kind":"check","at":2,"exit":75}
{"kind":"check","at":3,"exit":0}"#,
            0,
        );
        let failed: Vec<bool> = records
            .iter()
            .filter_map(|record| match record.kind {
                RecordKind::Check { failed } => Some(failed),
                RecordKind::Tool { .. }
                | RecordKind::Usage { .. }
                | RecordKind::Context { .. }
                | RecordKind::Other => None,
            })
            .collect();

        assert_eq!(failed, [true, false, false]);
    }

    #[test]
    fn a_stop_record_belongs_to_the_turn_it_closes_not_the_one_just_before() {
        let turn = |at, ended_at| RingTurn {
            at,
            ended_at: Some(ended_at),
            ended: true,
            prompt: None,
            files: Vec::new(),
        };
        // The hook stamps records before the turn's end is written, here 2s after the previous turn's.
        let ring = [turn(0, 100_000), turn(102_000, 106_000)];
        let records = parse_records(r#"{"kind":"context","at":105000,"added":700,"end":900}"#, 0);
        let added: Vec<Option<i64>> = entries_of(&ring, &records, 200_000)
            .iter()
            .map(|entry| entry.context_added)
            .collect();

        assert_eq!(added, [Some(700), None]);
    }
}
