//! A finished workspace's turn log: the history's turns joined with the ring, the typed prompts and what the
//! conversation still holds. Nothing here is stored.

use std::collections::BTreeMap;
use std::fs;
use std::ops::Range;
use std::path::Path;

use ob_proto::gui::{
    FinishedTurn, FinishedTurnText, FinishedTurns, ToolCalls, TurnChecks, TurnFile,
};
use ob_turn::timeline::{Record, RecordKind, RingTurn, entries_of, record_of};
use serde::Deserialize;
use serde_json::Value;

/// A prompt is typed up to this long before the hook stamps its turn.
const PROMPT_SKEW_MS: u64 = 2_000;
const MAX_TURN_LINES: usize = 2_000;

/// One message of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Said {
    pub at: u64,
    pub agent: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    pub ws: String,
    /// The workspace's history lines.
    pub history: Vec<Value>,
    /// The ring's turns, which alone hold the changed files.
    pub ring: Vec<Changed>,
    /// Typed prompts, redacted when they were kept, with when.
    pub typed: Vec<(u64, String)>,
}

/// What the ring keeps of one turn.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
    pub at: u64,
    pub ended_at: Option<u64>,
    pub files: Option<Vec<TurnFile>>,
}

fn whole_number(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

fn lines_of(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The stored files of `ws` that outlive it. A missing one holds nothing.
#[must_use]
pub fn read(meta: &Path, ws: &str) -> Input {
    let ring = ob_turn::ring::json(&ob_turn::ring::read(meta, ws));
    let ring = ring
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|turn| {
            Some(Changed {
                at: whole_number(turn, "at")?,
                ended_at: whole_number(turn, "endedAt"),
                files: turn
                    .get("files")
                    .and_then(|files| serde_json::from_value(files.clone()).ok()),
            })
        })
        .collect();
    let typed = lines_of(&meta.join("human-input").join(format!("{ws}.jsonl")))
        .iter()
        .filter_map(|row| {
            Some((
                whole_number(row, "at")?,
                row.get("text")?.as_str()?.to_owned(),
            ))
        })
        .collect();

    Input {
        ws: ws.to_owned(),
        history: lines_of(&ob_turn::timeline::history_file(meta, ws)),
        ring,
        typed,
    }
}

/// The sessions the history names, in no order.
#[must_use]
pub fn sessions(input: &Input) -> Vec<String> {
    let mut found: Vec<String> = input
        .history
        .iter()
        .filter_map(|line| line.get("session")?.as_str())
        .filter(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-'))
        .map(str::to_owned)
        .collect();

    found.sort_unstable();
    found.dedup();
    found
}

/// Start to end of every turn the history or the ring names. A turn that never stopped runs to its
/// last call, check or usage record before the next one.
fn spans(input: &Input) -> BTreeMap<u64, u64> {
    let ringed = input.ring.iter().map(|turn| (turn.at, turn.ended_at));
    let recorded = input
        .history
        .iter()
        .filter(|line| line.get("kind").and_then(Value::as_str) == Some("turn"))
        .filter_map(|line| {
            Some((
                whole_number(line, "startedAt")?,
                Some(whole_number(line, "at")?),
            ))
        });
    // a later record of the same start wins
    let ends: BTreeMap<u64, Option<u64>> = ringed.chain(recorded).collect();
    let mut seen: Vec<u64> = input
        .history
        .iter()
        .filter_map(record_of)
        .filter(|record| record.kind != RecordKind::Other)
        .map(|record| record.at)
        .collect();

    seen.sort_unstable();

    ends.iter()
        .map(|(&at, &ended)| {
            let next = ends
                .range(at.saturating_add(1)..)
                .next()
                .map_or(u64::MAX, |(next, _)| *next);
            let last = seen
                .get(..seen.partition_point(|&record| record < next))
                .and_then(<[u64]>::last)
                .map_or(at, |&record| record.max(at));

            (at, ended.unwrap_or(last))
        })
        .collect()
}

fn next_turn(spans: &BTreeMap<u64, u64>, at: u64) -> Option<u64> {
    spans
        .range(at.saturating_add(1)..)
        .next()
        .map(|(next, _)| *next)
}

/// The earliest a prompt of the turn at `at` was typed; never as early as the turn before it.
fn prompts_from(spans: &BTreeMap<u64, u64>, at: u64) -> u64 {
    let skewed = at.saturating_sub(PROMPT_SKEW_MS);

    spans
        .range(..at)
        .next_back()
        .map_or(skewed, |(before, _)| skewed.max(before.saturating_add(1)))
}

/// When a prompt of the turn at `at` could have been typed.
fn prompts_of(spans: &BTreeMap<u64, u64>, at: u64) -> Range<u64> {
    let until = next_turn(spans, at).map_or(u64::MAX, |next| prompts_from(spans, next));

    prompts_from(spans, at)..until
}

/// The messages of the turn at `at`. A prompt may be stamped just before its turn; a reply never is.
fn within<'said>(
    said: &'said [Said],
    spans: &BTreeMap<u64, u64>,
    at: u64,
) -> impl DoubleEndedIterator<Item = &'said Said> {
    let replies = at..next_turn(spans, at).unwrap_or(u64::MAX);
    let prompts = prompts_of(spans, at);

    said.iter().filter(move |message| {
        if message.agent {
            replies.contains(&message.at)
        } else {
            prompts.contains(&message.at)
        }
    })
}

fn printable(line: &str) -> String {
    line.chars()
        .filter(|ch| !ch.is_control() || *ch == '\t')
        .collect()
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(|line| printable(line).trim().to_owned())
        .find(|line| !line.is_empty())
}

/// Every turn, oldest first. `said` is what the conversation still holds.
#[must_use]
pub fn turns(input: &Input, said: &[Said]) -> FinishedTurns {
    let spans = spans(input);
    let ring: Vec<RingTurn> = spans
        .iter()
        .map(|(&at, &ended)| RingTurn {
            at,
            ended_at: Some(ended),
            ended: true,
            prompt: None,
            files: Vec::new(),
        })
        .collect();
    let records: Vec<Record> = input.history.iter().filter_map(record_of).collect();
    let files: BTreeMap<u64, &Vec<TurnFile>> = input
        .ring
        .iter()
        .filter_map(|turn| Some((turn.at, turn.files.as_ref()?)))
        .collect();
    let mut entries = entries_of(&ring, &records, 0);

    entries.reverse();

    let turns = entries
        .into_iter()
        .map(|entry| {
            let at = entry.at;
            let window = prompts_of(&spans, at);
            let prompt = input
                .typed
                .iter()
                .find(|(typed, _)| window.contains(typed))
                .and_then(|(_, text)| first_line(text));

            FinishedTurn {
                at,
                ended_at: entry.ended_at.unwrap_or(at),
                prompt,
                context_added: entry.context_added,
                tools: entry
                    .tools
                    .into_iter()
                    // their inner calls are counted already
                    .filter(|(tool, _)| !matches!(tool.as_str(), "REPL" | "Poll"))
                    .map(|(tool, calls)| ToolCalls { tool, calls })
                    .collect(),
                checks: (entry.checks > 0).then_some(TurnChecks {
                    run: entry.checks,
                    failed: entry.failed_checks,
                }),
                files: files.get(&at).map(|found| (*found).clone()),
                ending: within(said, &spans, at)
                    .rfind(|message| message.agent)
                    .and_then(|message| first_line(&message.text)),
                readable: within(said, &spans, at).next().is_some(),
            }
        })
        .collect();

    FinishedTurns {
        ws: input.ws.clone(),
        turns,
    }
}

/// The whole text of the turn at `at`; no lines once the conversation is gone.
#[must_use]
pub fn turn(input: &Input, said: &[Said], at: u64) -> FinishedTurnText {
    let spans = spans(input);
    let lines = spans
        .contains_key(&at)
        .then(|| within(said, &spans, at))
        .into_iter()
        .flatten()
        .flat_map(|message| {
            let mark = if message.agent { "" } else { "> " };

            message
                .text
                .lines()
                .map(move |line| format!("{mark}{}", printable(line)))
                .chain([String::new()])
        })
        .collect();

    FinishedTurnText {
        ws: input.ws.clone(),
        at,
        lines: capped(lines),
    }
}

/// The head and the tail of a long turn, so its final reply stays.
fn capped(lines: Vec<String>) -> Vec<String> {
    let Some(left_out) = lines
        .len()
        .checked_sub(MAX_TURN_LINES)
        .filter(|over| *over > 0)
    else {
        return lines;
    };
    let half = MAX_TURN_LINES / 2;
    let tail = lines.len().saturating_sub(half);

    lines
        .iter()
        .take(half)
        .cloned()
        .chain([format!("… {left_out} lines left out …")])
        .chain(lines.iter().skip(tail).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn said(at: u64, agent: bool, text: &str) -> Said {
        Said {
            at,
            agent,
            text: text.to_owned(),
        }
    }

    fn input() -> Input {
        Input {
            ws: "w".to_owned(),
            history: vec![
                json!({"kind": "turn", "at": 20_000, "startedAt": 10_000, "session": "s-1"}),
                json!({"kind": "claude", "event": "PreToolUse", "tool": "Read", "at": 11_000, "session": "s-1"}),
                json!({"kind": "check", "exit": 1, "at": 12_000}),
                json!({"kind": "turn", "at": 60_000, "startedAt": 50_000, "session": "../x"}),
            ],
            ring: vec![Changed {
                at: 50_000,
                ended_at: Some(60_000),
                files: Some(vec![TurnFile {
                    repo: "r".to_owned(),
                    path: "a.rs".to_owned(),
                    added: 2,
                    deleted: 1,
                }]),
            }],
            typed: vec![(9_500, "Plan it.\nThen stop.".to_owned())],
        }
    }

    #[test]
    fn a_pruned_conversation_keeps_the_figures_and_the_typed_prompt() {
        let found = turns(&input(), &[]);
        let first = &found.turns[0];

        assert_eq!(
            (first.prompt.as_deref(), first.ended_at, first.readable),
            (Some("Plan it."), 20_000, false)
        );
        assert_eq!(first.checks, Some(TurnChecks { run: 1, failed: 1 }));
        assert_eq!(first.tools.len(), 1);
        // the ring dropped it, so its changes are unknown rather than none
        assert_eq!(first.files, None);
        assert_eq!(found.turns[1].files.as_ref().map(Vec::len), Some(1));
        assert_eq!(turn(&input(), &[], 10_000).lines, Vec::<String>::new());
    }

    #[test]
    fn a_turn_reads_its_own_messages_only() {
        let said = [
            said(10_100, false, "Plan it."),
            said(19_000, true, "The plan has 6 steps.\nMore."),
            said(50_100, false, "Go."),
            said(59_000, true, "Done."),
        ];
        let found = turns(&input(), &said);

        assert_eq!(
            found
                .turns
                .iter()
                .map(|turn| (turn.ending.as_deref(), turn.readable))
                .collect::<Vec<_>>(),
            [(Some("The plan has 6 steps."), true), (Some("Done."), true)]
        );
        assert_eq!(
            turn(&input(), &said, 50_000).lines,
            ["> Go.", "", "Done.", ""]
        );
        assert_eq!(turn(&input(), &said, 1).lines, Vec::<String>::new());
    }

    #[test]
    fn a_reply_just_before_the_next_prompt_stays_in_its_turn() {
        let said = [said(49_500, true, "Done."), said(49_600, false, "Go.")];
        let found = turns(&input(), &said);

        assert_eq!(found.turns[0].ending.as_deref(), Some("Done."));
        assert_eq!(turn(&input(), &said, 50_000).lines, ["> Go.", ""]);
    }

    #[test]
    fn a_turn_that_never_stopped_keeps_its_calls() {
        let cut = Input {
            history: vec![
                json!({"kind": "claude", "event": "PreToolUse", "tool": "Read", "at": 7_000}),
                json!({"kind": "teardown", "at": 900_000}),
            ],
            ring: vec![Changed {
                at: 1_000,
                ended_at: None,
                files: None,
            }],
            ..Input::default()
        };
        let first = &turns(&cut, &[]).turns[0];

        assert_eq!((first.ended_at, first.tools.len()), (7_000, 1));
    }

    #[test]
    fn turns_close_together_keep_their_own_prompt() {
        let ring = |at| Changed {
            at,
            ended_at: None,
            files: None,
        };
        let quick = Input {
            ring: vec![ring(10_000), ring(11_000)],
            typed: vec![(10_000, "One.".to_owned()), (11_000, "Two.".to_owned())],
            ..Input::default()
        };

        assert_eq!(
            turns(&quick, &[])
                .turns
                .iter()
                .map(|turn| turn.prompt.as_deref())
                .collect::<Vec<_>>(),
            [Some("One."), Some("Two.")]
        );
    }

    #[test]
    fn a_long_turn_keeps_its_head_and_its_final_reply() {
        let long = format!("{}Done.", "line\n".repeat(2_500));
        let lines = turn(&input(), &[said(10_100, true, &long)], 10_000).lines;

        assert_eq!(
            (lines.len(), lines[1_000].as_str(), lines[1_999].as_str()),
            (2_001, "… 502 lines left out …", "Done.")
        );
    }

    #[test]
    fn only_a_plain_session_id_names_a_file() {
        assert_eq!(sessions(&input()), ["s-1"]);
    }
}
