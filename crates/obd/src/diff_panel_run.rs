use std::path::Path;

use ob_action::{DiffView, Failure, RepoDiff};
use ob_proto::gui::DiffPanel;
use ob_work::PanelTarget;
use serde_json::json;

use crate::diff_run::DiffHandle;
use crate::handler::Reply;

const PREFIX: &str = "/view/diff-panel/";

#[must_use]
pub(crate) fn panel_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.starts_with('.') && !name.contains('/'))
}

fn split_repo(shown: &str) -> (&str, &str) {
    shown.split_once('/').unwrap_or(("", shown))
}

fn recorded_part(shown: &str, patch: &str) -> RepoDiff {
    let (repo, _) = split_repo(shown);
    let mut headers = true;
    let diff = patch
        .split_inclusive('\n')
        .map(|line| {
            headers &= !line.starts_with("@@");
            if headers && !repo.is_empty() {
                line.replace(&format!(" a/{repo}/"), " a/")
                    .replace(&format!(" b/{repo}/"), " b/")
            } else {
                line.to_owned()
            }
        })
        .collect();

    RepoDiff {
        repo: repo.to_owned(),
        diff,
        base: None,
        notes: None,
        index: None,
        error: None,
    }
}

fn file_part(diff: &str, file: &str) -> String {
    let wanted = format!(" b/{file}");
    let mut kept = String::new();
    let mut inside = false;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            inside = line.trim_end().ends_with(&wanted);
        }
        if inside {
            kept.push_str(line);
        }
    }

    kept
}

fn only_file(view: DiffView, shown: &str) -> Vec<RepoDiff> {
    let (repo, file) = split_repo(shown);

    view.repos
        .into_iter()
        .filter(|part| part.repo == repo)
        .map(|part| RepoDiff {
            diff: file_part(&part.diff, file),
            notes: None,
            ..part
        })
        .filter(|part| !part.diff.is_empty())
        .collect()
}

fn turn_part(handle: &DiffHandle, ws: &str, at: i64) -> Result<DiffView, Failure> {
    let meta = crate::files::meta_dir(handle.root());
    let mut view = crate::diff_turn::view(&handle.host, &meta, ws, u64::try_from(at).ok())?;
    handle.annotate(ws, &mut view);

    Ok(view)
}

fn panel(handle: &DiffHandle, ws: &str, now_ms: i64) -> Result<DiffPanel, Failure> {
    let meta = crate::files::meta_dir(handle.root());
    let (seq, target) = ob_work::current_panel(&meta, ws, now_ms);
    let seq = u64::try_from(seq).unwrap_or_default();
    let Some(target) = target else {
        return Ok(DiffPanel {
            seq,
            ..DiffPanel::default()
        });
    };
    let (title, repos, note) = match target {
        PanelTarget::Turn { at } => {
            let view = turn_part(handle, ws, at)?;
            let title = view
                .turn
                .as_ref()
                .map_or_else(|| "Turn".to_owned(), |turn| format!("Turn {}", turn.clock));

            (title, view.repos, view.note)
        }
        PanelTarget::Edit { id, path, turn_at } => {
            let folder = handle.root().join(ws);
            let shown = Path::new(&path).strip_prefix(&folder).map_or_else(
                |_| path.trim_start_matches('/').to_owned(),
                |rel| rel.to_string_lossy().into_owned(),
            );
            let title = format!("Edit \u{b7} {shown}");
            let recorded = ob_work::recorded_edit(&meta, ws, &id);
            let repos = match (recorded, turn_at) {
                (Some((_, patch)), _) => vec![recorded_part(&shown, &patch)],
                (None, Some(at)) => only_file(turn_part(handle, ws, at)?, &shown),
                (None, None) => Vec::new(),
            };
            let note = repos
                .is_empty()
                .then(|| "No record of that edit".to_owned());

            (title, repos, note)
        }
    };
    let repos = serde_json::to_value(repos)
        .and_then(serde_json::from_value)
        .map_err(|error| Failure::new(error.to_string()))?;

    Ok(DiffPanel {
        seq,
        open: true,
        title,
        repos,
        note,
    })
}

pub(crate) async fn answer(handle: &DiffHandle, ws: &str) -> Reply {
    let (worker, name) = (handle.clone(), ws.to_owned());
    let now = jiff::Timestamp::now().as_millisecond();
    let built = crate::meter::blocking("view", format!("diff-panel/{ws}"), move || {
        panel(&worker, &name, now)
    });
    match built.await {
        Ok(Ok(panel)) => Reply::json(200, &json!(panel)),
        Ok(Err(error)) => Reply::json(404, &json!({ "error": error.to_string() })),
        Err(_) => Reply::json(500, &json!({ "error": "panel read aborted" })),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const PATCH: &str = "diff --git a/app/a.rs b/app/a.rs\n--- a/app/a.rs\n+++ b/app/a.rs\n@@ -1,1 +1,1 @@\n-x a/app/\n+y\n";

    fn root_with(state: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = crate::files::meta_dir(root.path()).join("diff-panel");
        std::fs::create_dir_all(&dir).expect("panel dir");
        std::fs::write(dir.join("w.json"), state).expect("state");
        let record = json!({"id": "t1", "path": "/r/w/app/a.rs", "patch": PATCH});
        std::fs::write(dir.join("w.edits.jsonl"), format!("{record}\n")).expect("edits");
        root
    }

    #[test]
    fn a_recorded_edit_is_shown_under_its_repo_with_the_lines_untouched() {
        let root = root_with("{}");
        let path = root.path().join("w").join("app").join("a.rs");
        let state = json!({"open": true, "seq": 4, "lastInputAt": 1,
            "target": {"kind": "edit", "id": "t1", "path": path}});
        let dir = crate::files::meta_dir(root.path()).join("diff-panel");
        std::fs::write(dir.join("w.json"), state.to_string()).expect("state");

        let panel = panel(&DiffHandle::new(root.path().to_path_buf()), "w", 100).expect("panel");

        assert_eq!(
            (
                panel.seq,
                panel.open,
                panel.title.as_str(),
                panel
                    .repos
                    .first()
                    .map(|part| (part.repo.as_str(), part.diff.as_str())),
            ),
            (
                4,
                true,
                "Edit \u{b7} app/a.rs",
                Some((
                    "app",
                    "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-x a/app/\n+y\n"
                )),
            )
        );
    }

    #[rstest]
    #[case::closed(r#"{"open":false,"seq":7}"#, 7, false, None)]
    #[case::an_edit_never_recorded(
        r#"{"open":true,"seq":2,"lastInputAt":1,"target":{"kind":"edit","id":"gone","path":"/x/a.rs"}}"#,
        2,
        true,
        Some("No record of that edit")
    )]
    #[case::an_idle_one(
        r#"{"open":true,"seq":3,"lastInputAt":-30000,"target":{"kind":"turn","at":1}}"#,
        3,
        false,
        None
    )]
    fn a_panel_with_nothing_to_draw_says_why(
        #[case] state: &str,
        #[case] seq: u64,
        #[case] open: bool,
        #[case] note: Option<&str>,
    ) {
        let root = root_with(state);

        let panel = panel(&DiffHandle::new(root.path().to_path_buf()), "w", 100).expect("panel");

        assert_eq!(
            (
                panel.seq,
                panel.open,
                panel.note.as_deref(),
                panel.repos.len()
            ),
            (seq, open, note, 0)
        );
    }

    #[test]
    fn only_the_wanted_file_of_a_turn_is_kept() {
        let diff = "diff --git a/a.rs b/a.rs\n+a\ndiff --git a/b.rs b/b.rs\n+b\n";

        assert_eq!(file_part(diff, "b.rs"), "diff --git a/b.rs b/b.rs\n+b\n");
    }
}
