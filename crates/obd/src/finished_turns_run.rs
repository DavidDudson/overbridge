//! `GET /view/finished-turns/<ws>` and `/view/finished-turn/<ws>/<at>`. They are built here because the
//! conversation is outside `<meta>`, where `ob-view` does not read.

use std::fs;
use std::path::{Path, PathBuf};

use ob_chat::ChatEvent;
use ob_view::finished;
use ob_view::finished_turns::{self, Input, Said};
use ob_view::read::ViewError;
use serde::Serialize;
use serde_json::Value;

use crate::thread_run::env_var;

pub(crate) const LOG: &str = "finished-turns";
pub(crate) const ONE: &str = "finished-turn";

/// The words of `event` and whether the agent said them.
fn spoken(event: ChatEvent) -> Option<(bool, String)> {
    if let ChatEvent::User { text } = event {
        return Some((false, text));
    }

    if let ChatEvent::Assistant { text, .. } = event {
        return Some((true, text));
    }

    None
}

/// What was typed and said in one conversation file, as the thread view reads it.
fn said_in(jsonl: &str) -> impl Iterator<Item = Said> {
    jsonl.lines().flat_map(|line| {
        let at = serde_json::from_str::<Value>(line)
            .ok()
            .and_then(|value| ob_time::parse_utc_ms(value.get("timestamp")?.as_str()?))
            .and_then(|at| u64::try_from(at).ok());

        at.into_iter().flat_map(move |at| {
            ob_chat::claude_events(line)
                .into_iter()
                .filter_map(spoken)
                .filter(|(_, text)| !text.trim().is_empty())
                .map(move |(agent, text)| Said { at, agent, text })
        })
    })
}

/// The folders its agent may have started in: the workspace and each repo it held.
fn folders(
    root: &Path,
    ws: &str,
    repos: &[String],
    var: &dyn Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    let home = root.join(ws);

    std::iter::once(home.clone())
        .chain(repos.iter().map(|repo| home.join(repo)))
        .filter_map(|dir| ob_launch::transcript_dir(var, &dir.to_string_lossy()))
        .collect()
}

fn conversation(folders: &[PathBuf], sessions: &[String]) -> Vec<Said> {
    let mut said: Vec<Said> = sessions
        .iter()
        .flat_map(|session| {
            folders.iter().filter_map(move |dir| {
                fs::read_to_string(dir.join(format!("{session}.jsonl"))).ok()
            })
        })
        .flat_map(|text| said_in(&text).collect::<Vec<_>>())
        .collect();

    said.sort_by_key(|message| message.at);
    said
}

/// What a finished workspace left, and its conversation as far as it is still held.
fn load(
    root: &Path,
    meta: &Path,
    ws: &str,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<(Input, Vec<Said>), ViewError> {
    let missing = || ViewError::NoWorkspace(ws.to_owned());
    let record = Some(ws)
        .filter(|ws| !ws.is_empty() && !ws.starts_with('.') && !ws.contains(['/', '\\']))
        .ok_or_else(missing)
        .and_then(|ws| {
            ob_fs::outcome::read(meta, ws).map_err(|err| ViewError::State(err.to_string()))
        })?
        .ok_or_else(missing)?;
    let repos = finished::repos(&record);
    let input = finished_turns::read(meta, ws);
    let said = conversation(
        &folders(root, ws, &repos, var),
        &finished_turns::sessions(&input),
    );

    Ok((input, said))
}

fn model(value: impl Serialize) -> Result<Value, ViewError> {
    serde_json::to_value(value).map_err(|err| ViewError::State(err.to_string()))
}

fn answer(
    root: &Path,
    meta: &Path,
    rest: &str,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<Value, ViewError> {
    let no_view = || ViewError::NoView(rest.to_owned());
    let parts: Vec<&str> = rest.split('/').collect();

    match parts.as_slice() {
        [LOG, ws] => {
            let (input, said) = load(root, meta, ws, var)?;

            model(finished_turns::turns(&input, &said))
        }
        [ONE, ws, at] => {
            let at = at.parse().map_err(|_unparsed| no_view())?;
            let (input, said) = load(root, meta, ws, var)?;

            model(finished_turns::turn(&input, &said, at))
        }
        _ => Err(no_view()),
    }
}

/// Whether `rest` is one of these views.
pub(crate) fn serves(rest: &str) -> bool {
    matches!(rest.split('/').next(), Some(LOG | ONE))
}

pub(crate) fn view(root: &Path, meta: &Path, rest: &str) -> Result<Value, ViewError> {
    answer(root, meta, rest, &env_var)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_finished_workspace_reads_its_conversation_until_it_is_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (root, meta, claude) = (
            dir.path().join("root"),
            dir.path().join("meta"),
            dir.path().join("claude"),
        );
        let var = |name: &str| {
            (name == "CLAUDE_CONFIG_DIR").then(|| claude.to_string_lossy().into_owned())
        };
        let write = |file: PathBuf, text: String| {
            fs::create_dir_all(file.parent().expect("parent")).expect("folder");
            fs::write(file, text).expect("write");
        };
        // released before removal, so only a layer names it
        write(
            meta.join("outcomes/w.json"),
            json!({"ws": "w", "end": {"at": 9, "repos": []}, "layers": {"r/b": {"repo": "r"}}})
                .to_string(),
        );
        write(
            meta.join("history/w.jsonl"),
            json!({"kind": "turn", "at": 5000, "startedAt": 1000, "session": "s"}).to_string(),
        );
        let transcript = ob_launch::transcript_dir(&var, &root.join("w/r").to_string_lossy())
            .expect("folder")
            .join("s.jsonl");
        write(
            transcript.clone(),
            [
                json!({"type": "user", "timestamp": "1970-01-01T00:00:01.100Z", "message": {"content": "Go."}}),
                json!({"type": "user", "isMeta": true, "timestamp": "1970-01-01T00:00:01.200Z", "message": {"content": "injected"}}),
                json!({"type": "user", "timestamp": "1970-01-01T00:00:01.300Z", "message": {"content": "<task-notification>done</task-notification>"}}),
                json!({"type": "assistant", "timestamp": "1970-01-01T00:00:04Z", "message": {"content": [{"type": "text", "text": "Done."}]}}),
            ]
            .map(|line| line.to_string())
            .join("\n"),
        );
        let read = |rest: &str| answer(&root, &meta, rest, &var).expect("view");

        assert_eq!(
            read("finished-turn/w/1000")["lines"],
            json!(["> Go.", "", "Done.", ""])
        );
        assert_eq!(read("finished-turns/w")["turns"][0]["ending"], "Done.");

        fs::remove_file(transcript).expect("prune");

        assert_eq!(read("finished-turns/w")["turns"][0]["readable"], false);
        assert_eq!(
            answer(&root, &meta, "finished-turns/other", &var).map_err(|err| err.to_string()),
            Err("no workspace other".to_owned())
        );
    }
}
