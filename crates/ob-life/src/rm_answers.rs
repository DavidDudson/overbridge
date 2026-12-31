//! The answered questions of a workspace's asks log, which the outcome record keeps past its removal.

use std::collections::BTreeMap;
use std::path::Path;

use ob_fs::outcome::Answer;
use serde_json::Value;

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|found| !found.is_empty())
        .map(str::to_owned)
}

fn list<'a>(row: &'a Value, key: &str) -> &'a [Value] {
    row.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Each answer beside the question it was given to; rows without wording are dropped.
fn parse(log: &str) -> Vec<Answer> {
    let rows: Vec<Value> = log
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let of = |event: &'static str| {
        rows.iter()
            .filter(move |row| row.get("event").and_then(Value::as_str) == Some(event))
    };
    let asked: BTreeMap<&str, &[Value]> = of("asked")
        .filter_map(|row| Some((row.get("id")?.as_str()?, list(row, "questions"))))
        .collect();

    of("answered")
        .filter_map(|row| {
            let at = row.get("at")?.as_u64()?;
            let questions = asked.get(row.get("id")?.as_str()?)?;

            Some(questions.iter().zip(list(row, "answers")).filter_map(
                move |(question, answer)| {
                    Some(Answer {
                        at,
                        question: text(question, "question")?,
                        answer: text(answer, "answer")?,
                        note: text(answer, "note"),
                    })
                },
            ))
        })
        .flatten()
        .collect()
}

/// The answers `<meta>/asks/<ws>.jsonl` holds; none when it cannot be read.
pub(crate) fn answers(meta: &Path, ws: &str) -> Vec<Answer> {
    std::fs::read(meta.join("asks").join(format!("{ws}.jsonl")))
        .map_or_default(|bytes| parse(&String::from_utf8_lossy(&bytes)))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_answer_is_kept_beside_its_question_and_nothing_else_is() {
        let log = concat!(
            r#"{"at":1,"event":"asked","id":"a","count":2,"questions":[{"question":"Keep how long?"},{"question":"Ship?"}]}"#,
            "\n",
            r#"{"at":2,"event":"answered","id":"a","answers":[{"answer":"30 days","note":"for now"},{"answer":""}]}"#,
            "\ntorn{\n",
            r#"{"at":3,"event":"asked","id":"b","count":1}"#,
            "\n",
            r#"{"at":4,"event":"answered","id":"b"}"#,
        );

        assert_eq!(
            parse(log),
            [Answer {
                at: 2,
                question: "Keep how long?".to_owned(),
                answer: "30 days".to_owned(),
                note: Some("for now".to_owned()),
            }]
        );
    }
}
