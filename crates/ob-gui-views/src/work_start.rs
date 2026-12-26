use std::collections::BTreeMap;

use ob_gui_api::Token;
use ob_proto::gui::WorkRow;
use ob_worklist::{key_of, pick_repo, repo_prompt, row_repos};

use crate::call::{ActionCall, start_call};
use crate::lines::{Span, ViewLine, error_line};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartButton {
    pub repo: String,
    pub label: String,
    pub starting: bool,
}

#[derive(Debug)]
struct Picking {
    key: String,
    id: String,
    repos: Vec<String>,
}

#[derive(Debug)]
struct Run {
    key: String,
    refused: Option<String>,
}

pub(crate) enum PickKey {
    Ignored,
    Used(Option<ActionCall>),
}

#[derive(Debug, Default)]
pub(crate) struct Starts {
    picking: Option<Picking>,
    runs: BTreeMap<(String, String), Run>,
}

impl Starts {
    pub(crate) fn begin(&mut self, work: &WorkRow) -> Option<ActionCall> {
        let repos = row_repos(work);
        if let [only] = repos.as_slice() {
            return self.post(key_of(work), only, &work.id);
        }
        self.picking = Some(Picking {
            key: key_of(work),
            id: work.id.clone(),
            repos: repos.into_iter().map(str::to_owned).collect(),
        });

        None
    }

    pub(crate) fn begin_in(&mut self, work: &WorkRow, repo: &str) -> Option<ActionCall> {
        self.picking = None;

        self.post(key_of(work), repo, &work.id)
    }

    pub(crate) fn pick_key(&mut self, name: &str) -> PickKey {
        let Some(picking) = self.picking.take() else {
            return PickKey::Ignored;
        };
        let repos: Vec<&str> = picking.repos.iter().map(String::as_str).collect();
        if let Some(repo) = pick_repo(name, &repos) {
            return PickKey::Used(self.post(picking.key, repo, &picking.id));
        }
        if !matches!(name, "escape" | "q") {
            self.picking = Some(picking);
        }

        PickKey::Used(None)
    }

    pub(crate) fn cancel_pick(&mut self) {
        self.picking = None;
    }

    pub(crate) fn drop_unlisted_pick(&mut self, listed: &[WorkRow]) {
        if self.picking.as_ref().is_some_and(|picking| {
            !listed
                .iter()
                .any(|work| work.id == picking.id && key_of(work) == picking.key)
        }) {
            self.picking = None;
        }
    }

    pub(crate) fn clear_refused(&mut self) {
        self.runs.retain(|_, run| run.refused.is_none());
    }

    fn post(&mut self, key: String, repo: &str, id: &str) -> Option<ActionCall> {
        if self.starting(repo, id) {
            return None;
        }
        self.runs
            .insert((repo.to_owned(), id.to_owned()), Run { key, refused: None });

        Some(start_call(repo, id))
    }

    fn starting(&self, repo: &str, id: &str) -> bool {
        self.runs
            .get(&(repo.to_owned(), id.to_owned()))
            .is_some_and(|run| run.refused.is_none())
    }

    pub(crate) fn answered(&mut self, repo: &str, id: &str, result: Result<(), String>) {
        let at = (repo.to_owned(), id.to_owned());
        match result {
            Ok(()) => {
                self.runs.remove(&at);
            }
            Err(error) => {
                if let Some(run) = self.runs.get_mut(&at) {
                    run.refused = Some(error.trim().replace('\n', " "));
                }
            }
        }
    }

    fn line(repo: &str, run: &Run) -> ViewLine {
        let key = &run.key;
        run.refused.as_ref().map_or_else(
            || ViewLine::plain(format!("Starting {key} in {repo}…"), Token::InkMuted),
            |error| error_line(&format!("Could not start {key} in {repo}: {error}")),
        )
    }

    pub(crate) fn lines(&self) -> Vec<ViewLine> {
        let prompt = self.picking.as_ref().map(|picking| {
            let repos: Vec<&str> = picking.repos.iter().map(String::as_str).collect();
            let asked = repo_prompt(&picking.key, &repos);
            ViewLine::plain(asked.trim_end_matches("   esc cancel"), Token::InkBright)
        });

        prompt
            .into_iter()
            .chain(
                self.runs
                    .iter()
                    .map(|((repo, _), run)| Self::line(repo, run)),
            )
            .collect()
    }

    pub(crate) fn buttons(&self, work: &WorkRow, idle: &str) -> Vec<StartButton> {
        let repos = row_repos(work);
        let several = repos.len() > 1;

        repos
            .into_iter()
            .map(|repo| {
                let starting = self.starting(repo, &work.id);
                let verb = if starting { "Starting" } else { idle };
                let label = match (several, starting) {
                    (true, false) => format!("{verb} in {repo}"),
                    (true, true) => format!("{verb} in {repo}…"),
                    (false, true) => format!("{verb}…"),
                    (false, false) => verb.to_owned(),
                };

                StartButton {
                    repo: repo.to_owned(),
                    label,
                    starting,
                }
            })
            .collect()
    }

    pub(crate) fn notes(&self, work: &WorkRow) -> Vec<Span> {
        self.runs
            .iter()
            .filter(|((_, id), run)| *id == work.id && run.key == key_of(work))
            .flat_map(|((repo, _), run)| Self::line(repo, run).spans)
            .collect()
    }
}
