//! The sidebar's background duties, run whether or not a sidebar is open: a `stage` history record
//! when a workspace's progress bar moves, and a run of each due card decorator.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ob_cli::Env;
use ob_proto::gui::Sidebar;
use ob_proto::state::State;
use ob_view::cards::{InputRepo, InputRow, decor_input, pending_proposals, progress_of_card};
use ob_work::decorate_list;
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};

use crate::files::meta_dir;
use crate::stage_notes::StageNotes;
use crate::view_run::now_ms;

/// Cheap to clone; every clone shares one duty.
#[derive(Debug, Clone)]
pub(crate) struct PaneHandle {
    env: Env,
    /// The command that runs `overbridge`.
    own: Vec<String>,
    notes: Arc<Mutex<StageNotes>>,
    busy: Arc<AtomicBool>,
}

impl PaneHandle {
    pub(crate) fn new(root: &Path, program: &OsStr) -> Self {
        Self {
            env: Env {
                root: root.to_path_buf(),
                cwd: root.to_path_buf(),
                name: None,
            },
            own: vec![program.to_string_lossy().into_owned()],
            notes: Arc::new(Mutex::new(StageNotes::new(
                meta_dir(root),
                Box::new(now_ms),
            ))),
            busy: Arc::default(),
        }
    }

    /// True for the one caller that may run a turn; `done` gives it back.
    pub(crate) fn begin(&self) -> bool {
        !self.busy.swap(true, Ordering::SeqCst)
    }

    pub(crate) fn done(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    /// One turn over the server's sidebar `view`; `held` names the workspaces whose `top` data it had,
    /// none when no daemon holds any.
    pub(crate) fn run(&self, view: &Sidebar, held: Option<&BTreeSet<String>>) {
        let mut notes = self.notes.lock().unwrap_or_else(PoisonError::into_inner);

        // an unreadable state hides no one, so it runs nothing
        let Some(state) = self.state() else {
            return;
        };
        let removing = removing_now(&state);
        let admin = state
            .workspaces
            .iter()
            .filter(|(_, record)| record.admin.is_some())
            .map(|(ws, _)| ws.clone());
        let hidden: BTreeSet<String> = admin.chain(removing.iter().cloned()).collect();

        let live = view
            .workspaces
            .iter()
            .filter(|row| !row.iceboxed && !removing.contains(&row.ws));

        for row in live {
            if let Some(progress) = row.state.as_ref().and_then(progress_of_card) {
                notes.note(
                    &row.ws,
                    &progress,
                    held.is_none_or(|held| held.contains(&row.ws)),
                );
            }
        }
        drop(notes);

        // the records are read by the panes; a run started now shows later
        let _records = decorate_list(&self.env, &self.own, "workspaces", &|| {
            let rows = decor_input(view, &hidden, &self.waiting(view));

            (json!({ "workspaces": rows }), input_key(&rows))
        });
    }
    fn waiting(&self, view: &Sidebar) -> BTreeSet<String> {
        let folder = meta_dir(&self.env.root).join("propose");

        view.workspaces
            .iter()
            .filter(|row| {
                std::fs::read(folder.join(format!("{}.json", row.ws)))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .is_some_and(|batch| pending_proposals(&batch) > 0)
            })
            .map(|row| row.ws.clone())
            .collect()
    }

    fn state(&self) -> Option<State> {
        std::fs::read(meta_dir(&self.env.root).join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }
}

/// The workspaces with a removal under way; a mark its killed worker left behind counts no longer.
fn removing_now(state: &State) -> BTreeSet<String> {
    let now = now_ms();

    state
        .workspaces
        .iter()
        .filter(|(_, record)| {
            ob_sweep::is_removing(record, now, |pid| {
                u32::try_from(pid).is_ok_and(ob_fs::liveness::pid_alive)
            })
        })
        .map(|(ws, _)| ws.clone())
        .collect()
}

fn json_of(repo: &InputRepo) -> String {
    let mut parts = vec![format!("\"repo\":{}", Value::from(repo.repo.as_str()))];

    parts.extend(
        repo.branch
            .iter()
            .map(|branch| format!("\"branch\":{}", Value::from(branch.as_str()))),
    );
    parts.extend(repo.pr.iter().map(|pr| format!("\"pr\":{pr}")));

    format!("{{{}}}", parts.join(","))
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// Keys a run's input by name, item, title and repos, so a change of agent state alone does not rerun before the refresh time.
fn input_key(rows: &[InputRow]) -> String {
    let each: Vec<String> = rows
        .iter()
        .map(|row| {
            let item = row
                .item
                .as_ref()
                .map_or_default(|item| format!(",\"item\":{}", Value::from(item.as_str())));
            let repos: Vec<String> = row.repos.iter().map(json_of).collect();

            format!(
                "{{\"name\":{}{item},\"title\":{},\"repos\":[{}]}}",
                Value::from(row.name.as_str()),
                Value::from(row.title.as_str()),
                repos.join(",")
            )
        })
        .collect();

    hex(&Sha1::digest(format!("[{}]", each.join(",")).as_bytes()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{InputRepo, InputRow, input_key};

    fn row(name: &str, item: Option<&str>, title: &str, repos: Vec<InputRepo>) -> InputRow {
        InputRow {
            name: name.to_owned(),
            item: item.map(str::to_owned),
            title: title.to_owned(),
            agent: Some("busy".to_owned()),
            lane: Some("working".to_owned()),
            repos,
        }
    }

    #[test]
    fn the_input_key_is_the_sha1_of_what_a_decorator_is_keyed_by() {
        let repo = InputRepo {
            repo: "r".to_owned(),
            branch: Some("b".to_owned()),
            pr: Some(3),
        };
        let rows = [
            row("a", Some("T-1"), "Alpha", vec![repo]),
            row("b", None, "Beta", Vec::new()),
        ];

        assert_eq!(input_key(&rows), "1bd90b545b9b4428726ac2dd249e1eb0b4062434");
    }
}
