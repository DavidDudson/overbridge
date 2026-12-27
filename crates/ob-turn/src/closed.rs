//! The history line that keeps a turn's category after the ring, which holds its prompt, has dropped it.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::ring;
use crate::timeline::{RingTurn, TurnFile, entries_of, record_of, whole};

/// History lines are appended as things happen, so one this much older than the turn ends the read.
const APPEND_SKEW_MS: f64 = 60_000.0;

/// The `turn` record of the newest turn in `ws`'s ring, classified from the records `history` holds for it.
#[must_use]
pub fn turn_record(meta: &Path, ws: &str, history: &Path, now: u64) -> Option<Value> {
    let turn = ring::read(meta, ws).pop()?;
    let text = fs::read(history).unwrap_or_default();

    record_from(&turn, &String::from_utf8_lossy(&text), now)
}

fn record_from(turn: &ring::Turn, history: &str, ended_at: u64) -> Option<Value> {
    let at = whole(turn.at);
    let records: Vec<_> = history
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .take_while(|line| {
            line.get("at")
                .and_then(Value::as_f64)
                .is_none_or(|found| found + APPEND_SKEW_MS >= turn.at)
        })
        .filter_map(|line| record_of(&line))
        .collect();
    let ring_turn = RingTurn {
        at,
        ended_at: Some(ended_at),
        ended: true,
        prompt: turn.prompt.clone(),
        files: turn
            .files
            .iter()
            .flatten()
            .map(|file| TurnFile {
                repo: file.repo.clone(),
                path: file.path.clone(),
                added: whole(file.added),
                deleted: whole(file.deleted),
            })
            .collect(),
    };
    let entry = entries_of(&[ring_turn], &records, ended_at).pop()?;

    Some(json!({"kind": "turn", "at": at, "endedAt": ended_at, "category": entry.category.name()}))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const HISTORY: &str = concat!(
        r#"{"kind":"check","at":500,"exit":1}"#,
        "\n",
        r#"{"kind":"claude","event":"PreToolUse","tool":"Edit","at":100000}"#,
        "\n",
        r#"{"kind":"check","at":101000,"exit":0}"#,
        "\n",
    );

    #[rstest]
    #[case::the_stated_goal_wins("/pickup 12", "feedback")]
    #[case::a_check_in_the_turn("fix it", "validating")]
    fn a_closed_turn_is_classified_from_its_prompt_and_records(
        #[case] prompt: &str,
        #[case] category: &str,
    ) {
        let turn = ring::Turn {
            at: 99_000.0,
            start: Vec::new(),
            end: None,
            prompt: Some(prompt.to_owned()),
            ended_at: None,
            files: None,
        };

        assert_eq!(
            record_from(&turn, HISTORY, 102_000),
            Some(json!({"kind": "turn", "at": 99_000, "endedAt": 102_000, "category": category}))
        );
    }
}
