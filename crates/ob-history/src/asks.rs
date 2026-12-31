//! `history --by asks`: every question put to the user, with the skill that asked, how long it waited and what came back,
//! read from `<meta>/asks` (written by the hook).

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::record::Record;
use crate::report::ago;
use crate::store;

fn rows(file: &Path) -> Vec<Value> {
    fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn at(row: &Value) -> f64 {
    row.get("at").and_then(Value::as_f64).unwrap_or(0.0)
}

fn string<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The command a prompt starts with: `/overbridge:ship-pr 1` is `ship-pr`.
fn slash(prompt: &str) -> Option<&str> {
    let word = prompt
        .trim_start()
        .strip_prefix('/')?
        .split_whitespace()
        .next()?;

    (!word.contains('/')).then(|| word.rsplit(':').next().unwrap_or(word))
}

/// The skill `record` starts, or `None` inside for a new or cleared session, which ends the one before.
fn started(record: &Record) -> Option<(f64, Option<String>)> {
    let Record::Claude(call) = record else {
        return None;
    };

    if call.event == "SessionStart" && matches!(call.source.as_deref(), Some("startup" | "clear")) {
        return Some((record.at(), None));
    }

    let label = call
        .label
        .as_deref()
        .filter(|_| call.tool.as_deref() == Some("Skill"))?;

    Some((
        record.at(),
        Some(label.rsplit(':').next().unwrap_or(label).to_owned()),
    ))
}

/// When the running skill of `ws` changed: `Skill` calls, typed slash commands and new sessions.
fn skills(meta: &Path, logs: &dyn store::Logs, ws: &str) -> Vec<(f64, Option<String>)> {
    let recorded = store::skill_records(logs, ws);
    let typed = rows(&meta.join("human-input").join(format!("{ws}.jsonl")))
        .into_iter()
        .filter_map(|row| Some((at(&row), Some(slash(string(&row, "text"))?.to_owned()))));

    recorded.iter().filter_map(started).chain(typed).collect()
}

/// One entry per question, with the answer beside it.
fn questions(asked: &Value, ended: Option<&Value>) -> Vec<Value> {
    let answers = ended
        .and_then(|row| row.get("answers"))
        .and_then(Value::as_array);

    asked
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, question)| {
            let mut out = question.clone();

            if let (Some(map), Some(Value::Object(answer))) =
                (out.as_object_mut(), answers.and_then(|all| all.get(index)))
            {
                map.extend(answer.clone());
            }

            out
        })
        .collect()
}

fn of_workspace(meta: &Path, logs: &dyn store::Logs, ws: &str, since: f64) -> Vec<Value> {
    let all = rows(&meta.join("asks").join(format!("{ws}.jsonl")));
    let ends: HashMap<&str, &Value> = all
        .iter()
        .filter(|row| string(row, "event") != "asked")
        .map(|row| (string(row, "id"), row))
        .collect();
    let asked: Vec<&Value> = all
        .iter()
        .filter(|row| string(row, "event") == "asked" && at(row) >= since)
        .collect();

    if asked.is_empty() {
        return Vec::new();
    }

    let changes = skills(meta, logs, ws);

    asked
        .into_iter()
        .map(|asked| {
            let ended = ends.get(string(asked, "id")).copied();
            let mut ask = Map::new();

            ask.insert("at".into(), asked.get("at").cloned().unwrap_or_default());
            ask.insert("ws".into(), ws.into());

            if let Some((_, Some(skill))) = changes
                .iter()
                .filter(|(when, _)| *when <= at(asked))
                .max_by(|first, second| first.0.total_cmp(&second.0))
            {
                ask.insert("skill".into(), skill.as_str().into());
            }

            let outcome = ended.map_or("open", |row| string(row, "event"));

            ask.insert("outcome".into(), outcome.into());

            if let Some(row) = ended.filter(|_| outcome != "refused") {
                let waited = (at(row) - at(asked)).max(0.0);

                ask.insert("waitMs".into(), crate::num::num(waited));
            }

            ask.insert(
                "count".into(),
                asked.get("count").cloned().unwrap_or_default(),
            );
            ask.insert("questions".into(), questions(asked, ended).into());

            Value::Object(ask)
        })
        .collect()
}

/// The asks at or after `since` of `ws`, or of every workspace, oldest first.
pub(crate) fn read(
    meta: &Path,
    logs: &dyn store::Logs,
    ws: Option<&str>,
    since: f64,
) -> Vec<Value> {
    let names = ws.map_or_else(
        || store::workspaces(&meta.join("asks")),
        |name| vec![name.to_owned()],
    );
    let mut asks: Vec<Value> = names
        .iter()
        .flat_map(|name| of_workspace(meta, logs, name, since))
        .collect();

    asks.sort_by(|first, second| at(first).total_cmp(&at(second)));
    asks
}

/// The asks as text: one head line each, then its questions.
pub(crate) fn lines(asks: &[Value], now: f64) -> Vec<String> {
    let mut out = Vec::new();

    for ask in asks {
        let skill = ask.get("skill").and_then(Value::as_str).unwrap_or("-");
        let waited = ask
            .get("waitMs")
            .and_then(Value::as_f64)
            .map_or_else(String::new, |ms| format!(" after {}", ago(ms)));

        out.push(format!(
            "{} ago  {}  {skill}  {}{waited}",
            ago(now - at(ask)),
            string(ask, "ws"),
            string(ask, "outcome"),
        ));

        for question in ask
            .get("questions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let options: Vec<&str> = question
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|option| string(option, "label"))
                .collect();

            out.push(format!("  {}", string(question, "question")));
            out.push(format!("    options: {}", options.join(" | ")));

            out.extend(["answer", "note"].iter().filter_map(|label| {
                Some(string(question, label))
                    .filter(|text| !text.is_empty())
                    .map(|text| format!("    {label}: {text}"))
            }));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_new_session_ends_the_skill_of_the_one_before() {
        let meta = tempfile::tempdir().unwrap();
        let put = |folder: &str, text: &str| {
            let dir = meta.path().join(folder);

            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("w.jsonl"), text).unwrap();
        };

        put(
            "history",
            concat!(
                r#"{"kind":"claude","at":1,"event":"PreToolUse","tool":"Skill","label":"overbridge:ship-pr"}"#,
                "\n",
                r#"{"kind":"claude","at":3,"event":"SessionStart","source":"startup"}"#,
                "\n",
            ),
        );
        put(
            "asks",
            concat!(
                r#"{"at":2,"event":"asked","id":"a","count":0}"#,
                "\n",
                r#"{"at":4,"event":"asked","id":"b","count":0}"#,
                "\n",
            ),
        );

        let skills: Vec<String> = read(meta.path(), &store::Files(meta.path()), None, 0.0)
            .iter()
            .map(|ask| string(ask, "skill").to_owned())
            .collect();

        assert_eq!(skills, ["ship-pr", ""]);
    }
}
