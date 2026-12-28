//! The history line that keeps a turn's category after the ring, which holds its prompt, has dropped it.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::ring;
use crate::snapshot::read_start;
use crate::timeline::{RingTurn, TurnFile, entries_of, record_of, whole};

/// History lines are appended as things happen, so one this much older than the turn ends the read.
const APPEND_SKEW_MS: f64 = 60_000.0;

/// The `turn` record of the turn the current snapshot started, classified from the records `history` holds for it.
#[must_use]
pub fn turn_record(meta: &Path, ws: &str, history: &Path, now: u64) -> Option<Value> {
    // a prompt whose snapshot failed leaves no start, and the ring's newest turn is then an older one
    let (started, _) = read_start(meta, ws)?;
    let turn = ring::read(meta, ws)
        .pop()
        .filter(|turn| (turn.at - started).abs() < 1.0)?;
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

    Some(
        json!({"kind": "turn", "at": ended_at, "startedAt": at, "category": entry.category.name()}),
    )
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
            Some(json!({"kind": "turn", "at": 102_000, "startedAt": 99_000, "category": category}))
        );
    }

    #[rstest]
    #[case::the_snapshot_of_this_turn(99_000, true)]
    #[case::no_snapshot_since_an_older_turn(150_000, false)]
    fn only_the_turn_the_snapshot_started_is_recorded(
        #[case] snapshot_at: u64,
        #[case] recorded: bool,
    ) -> std::io::Result<()> {
        let meta = tempfile::tempdir()?;
        let turn = ring::Turn {
            at: 99_000.0,
            start: Vec::new(),
            end: None,
            prompt: Some("fix it".to_owned()),
            ended_at: None,
            files: None,
        };
        ring::write(meta.path(), "w", &[turn])?;
        fs::write(
            crate::snapshot::turn_snapshot_path(meta.path(), "w"),
            json!({"at": snapshot_at, "trees": {}}).to_string(),
        )?;

        let line = turn_record(meta.path(), "w", &meta.path().join("none.jsonl"), 102_000);

        assert_eq!(line.is_some(), recorded);

        Ok(())
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_closed_turn_is_read_back() -> std::io::Result<()> {
        let meta = tempfile::tempdir()?;
        let turn = ring::Turn {
            at: 99_000.0,
            start: Vec::new(),
            end: None,
            prompt: Some("/pickup 12".to_owned()),
            ended_at: None,
            files: None,
        };
        ring::write(meta.path(), "w", &[turn])?;
        fs::write(
            crate::snapshot::turn_snapshot_path(meta.path(), "w"),
            json!({"at": 99_000, "trees": {}}).to_string(),
        )?;

        let line = turn_record(meta.path(), "w", &meta.path().join("none.jsonl"), 102_000)
            .map_or_else(String::new, |line| line.to_string());
        let Ok(ob_history::record::Record::Turn(row)) = serde_json::from_str(&line) else {
            panic!("not read as a turn record: {line}");
        };

        assert_eq!([row.at, row.started_at], [102_000.0, 99_000.0]);
        assert_eq!(row.category, "feedback");

        Ok(())
    }
}
