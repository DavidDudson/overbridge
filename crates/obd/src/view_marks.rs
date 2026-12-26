//! What the sidebar view needs of git and the reaper, which `ob-view` does not read.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use ob_finish::{GitFacts, claims_of, default_base};
use ob_git::CliGit;
use ob_guard::ship_ask::mark_live;
use ob_sidebar::{read_reap_marks, top_cache_fault};
use ob_state::{Finish, Finisher};
use ob_view::read::Tops;
use ob_view::sidebar::Marks;
use serde_json::Value;

fn json_at(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// Whether every commit the mark `key` of `record` names is still the head, with no PR.
fn live(root: &Path, ws: &str, record: &Value, key: &str) -> bool {
    let heads = record
        .get(key)
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object);
    let repos = record.get("repos").and_then(Value::as_object);

    heads
        .zip(repos)
        .is_some_and(|(heads, repos)| mark_live(heads, repos, root, ws))
}

/// Whether the agent of `ws` stopped, which is when its work is judged.
fn stopped(meta: &Path, ws: &str) -> bool {
    json_at(&meta.join("agent").join(format!("{ws}.json")))
        .get("state")
        .and_then(Value::as_str)
        == Some("done")
}

/// Where the marks are read from. `machine` is the machine view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub root: &'a Path,
    pub meta: &'a Path,
    pub machine: Option<&'a Value>,
    pub tops: &'a Tops,
}

/// The marks of every workspace in `state.json`.
pub(crate) fn marks(
    from: Sources<'_>,
    finisher: &Mutex<Finisher>,
    now_ms: f64,
) -> BTreeMap<String, Marks> {
    let Sources {
        root,
        meta,
        machine,
        tops,
    } = from;
    let state = json_at(&meta.join("state.json"));
    let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let reaped = read_reap_marks(machine, now_ms);
    let done: Vec<String> = workspaces
        .keys()
        .filter(|ws| !reaped.faults.contains_key(*ws) && stopped(meta, ws))
        .cloned()
        .collect();
    let git = GitFacts::new(
        CliGit::default(),
        meta.to_path_buf(),
        root.to_path_buf(),
        Box::new(|ws| claims_of(&state, ws)),
        Box::new(|repo| default_base(root, repo)),
    )
    .holding(Box::new(|ws| {
        tops.get(ws)
            .map(|held| Value::clone(held))
            .filter(|raw| top_cache_fault(raw).is_none())
    }));
    let verdicts = finisher
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .judge(&done, now_ms, |ws| git.facts(ws));

    workspaces
        .iter()
        .map(|(ws, record)| {
            let found = Marks {
                unsaved: reaped.unsaved.contains(ws) || reaped.faults.contains_key(ws),
                stalled: verdicts.get(ws) == Some(&Finish::Stalled),
                cleanup_live: live(root, ws, record, "cleanup"),
                local_review_live: live(root, ws, record, "localReview"),
                checks: false,
            };

            (ws.clone(), found)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_reapers_unsaved_and_faulted_workspaces_are_marked_while_its_reading_is_fresh() {
        let root = tempfile::tempdir().expect("tempdir");
        let state = json!({ "workspaces": { "a": {}, "b": {}, "c": {} } });

        std::fs::write(root.path().join("state.json"), state.to_string()).expect("write");

        let machine =
            json!({ "reap": { "at": 1000, "unsaved": ["a"], "faults": { "b": "unreadable" } } });
        let tops = Tops::default();
        let from = Sources {
            root: root.path(),
            meta: root.path(),
            machine: Some(&machine),
            tops: &tops,
        };
        let unsaved = |now| {
            marks(from, &Mutex::default(), now)
                .into_iter()
                .filter(|(_, found)| found.unsaved)
                .map(|(ws, _)| ws)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            (unsaved(2000.0), unsaved(90_000.0)),
            (vec!["a".to_owned(), "b".to_owned()], Vec::new())
        );
    }
}
