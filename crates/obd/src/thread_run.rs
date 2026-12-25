use std::fs;
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_fs::MetaDir;
use ob_gui_chat::claude_events;
use serde_json::{Value, json};

use crate::handler::Reply;

pub(crate) const PATH: &str = "/view/thread";

const KEY: &str = "thread";
const HISTORY: &str = "@root.jsonl";
const TAIL: u64 = 512 * 1024;
const POLL: Duration = Duration::from_secs(1);

type Var = dyn Fn(&str) -> Option<String>;

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn tail(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let from = file.metadata()?.len().saturating_sub(TAIL);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(from))?;
    file.take(TAIL).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();

    Ok(match text.split_once('\n') {
        Some((_cut, rest)) if from > 0 => rest.to_owned(),
        _whole => text,
    })
}

fn session(root: &Path) -> Option<String> {
    let history = MetaDir::open(root).ok()?.history_dir().join(HISTORY);

    tail(&history)
        .ok()?
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|record| record.get("session")?.as_str().map(str::to_owned))
        .filter(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-'))
}

fn transcript(root: &Path, var: &Var) -> Option<PathBuf> {
    let dir = ob_launch::transcript_dir(var, &root.to_string_lossy())?;

    Some(dir.join(format!("{}.jsonl", session(root)?)))
}

fn view(root: &Path, var: &Var) -> Value {
    let events = transcript(root, var)
        .and_then(|path| tail(&path).ok())
        .map_or_default(|text| claude_events(&text));

    json!({ "events": events })
}

pub(crate) async fn answer(root: PathBuf) -> Reply {
    tokio::task::spawn_blocking(move || Reply::json(200, &view(&root, &env_var)))
        .await
        .unwrap_or_else(|error| Reply::json(500, &json!({ "error": error.to_string() })))
}

type Stamp = Option<(PathBuf, u64, Option<SystemTime>)>;

fn stamp(root: &Path, var: &Var) -> Stamp {
    let path = transcript(root, var)?;
    let found = fs::metadata(&path).ok()?;

    Some((path, found.len(), found.modified().ok()))
}

pub async fn watch(root: PathBuf, publish: impl Fn(&str) + Send + Sync + 'static) {
    let mut tick = tokio::time::interval(POLL);
    let mut seen = None;
    loop {
        tick.tick().await;
        let folder = root.clone();
        let Ok(now) = tokio::task::spawn_blocking(move || stamp(&folder, &env_var)).await else {
            continue;
        };
        if now != seen {
            seen = now;
            publish(KEY);
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const LINE: &str = "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n";

    fn root_with(history: Option<&str>, transcript: Option<&str>) -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        let config = dir.path().join("claude");
        let text = config.to_string_lossy().into_owned();
        let var = move |name: &str| (name == "CLAUDE_CONFIG_DIR").then(|| text.clone());
        let meta = root.join(".overbridge/history");
        fs::create_dir_all(&meta).unwrap();
        if let Some(session) = history {
            let record = format!("{{\"session\":\"{session}\"}}\n{{\"event\":\"Stop\"}}\n");
            fs::write(meta.join(HISTORY), record).unwrap();
        }
        if let Some(body) = transcript {
            let folder = ob_launch::transcript_dir(&var, &root.to_string_lossy()).unwrap();
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("s1.jsonl"), body).unwrap();
        }
        let got = view(&root, &var);

        (dir, got)
    }

    #[test]
    fn the_stamp_moves_when_the_transcript_grows() {
        let (dir, _) = root_with(Some("s1"), Some(LINE));
        let root = dir.path().join("ws");
        let config = dir.path().join("claude").to_string_lossy().into_owned();
        let var = move |name: &str| (name == "CLAUDE_CONFIG_DIR").then(|| config.clone());
        let first = stamp(&root, &var);
        let same = stamp(&root, &var);
        let path = transcript(&root, &var).unwrap();
        fs::write(path, format!("{LINE}{LINE}")).unwrap();

        assert_eq!((first == same, first == stamp(&root, &var)), (true, false));
    }

    #[rstest]
    #[case::latest_session(Some("s1"), Some(LINE), json!({"events":[{"type":"user","text":"hi"}]}))]
    #[case::no_history(None, Some(LINE), json!({"events":[]}))]
    #[case::no_transcript(Some("s1"), None, json!({"events":[]}))]
    #[case::session_with_a_path(Some("../s1"), Some(LINE), json!({"events":[]}))]
    fn the_view_reads_the_orchestrators_session(
        #[case] history: Option<&str>,
        #[case] transcript: Option<&str>,
        #[case] want: Value,
    ) {
        assert_eq!(root_with(history, transcript).1, want);
    }
}
