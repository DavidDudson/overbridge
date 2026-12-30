//! The Repos page: the registered repos, the drops not saved yet and the add form.

use std::collections::BTreeMap;

use ob_proto::gui::{RegisteredRepo, RepoOnGithub};
use serde_json::{Value, json};

use crate::key::plain;

/// What the row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoAct {
    Drop,
    /// Pressed once on a repo workspaces hold: a second press drops it.
    Confirm,
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRow {
    pub name: String,
    pub on_github: String,
    /// GitHub knows it by another name.
    pub moved: bool,
    pub dropping: bool,
    pub shell: String,
    pub shell_from: String,
    pub workspaces: String,
    pub act: RepoAct,
}

/// Two entries for one GitHub repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    pub title: String,
    pub detail: String,
    /// The entry it is safe to drop.
    pub drop: String,
}

#[derive(Debug, Default)]
pub(crate) struct RepoEdits {
    /// By repo name, the workspaces its row named when it was dropped.
    pub(crate) drops: BTreeMap<String, Vec<String>>,
    confirm: Option<String>,
}

fn on_github(repo: &RegisteredRepo) -> String {
    match (repo.github, &repo.moved_to) {
        (RepoOnGithub::Found, _) => "Found".to_owned(),
        (RepoOnGithub::Moved, Some(to)) => format!("Redirects to {}", plain(to)),
        (RepoOnGithub::NoRemote, _) => "No GitHub remote".to_owned(),
        (RepoOnGithub::NotRead | RepoOnGithub::Moved | RepoOnGithub::Unknown, _) => {
            "Not checked yet".to_owned()
        }
    }
}

fn shell_from(repo: &RegisteredRepo) -> String {
    match (repo.shell_line, repo.own_shell) {
        (Some(line), true) => format!("set for this repo by config.yml line {line}"),
        (Some(line), false) => format!("set by config.yml line {line}"),
        (None, true) => "set for this repo".to_owned(),
        (None, false) => "global".to_owned(),
    }
}

fn effective_slug(repo: &RegisteredRepo) -> Option<String> {
    repo.moved_to
        .as_ref()
        .or(repo.slug.as_ref())
        .map(|slug| slug.to_lowercase())
}

impl RepoEdits {
    pub(crate) fn rows(&self, repos: &[RegisteredRepo]) -> Vec<RepoRow> {
        repos
            .iter()
            .map(|repo| {
                let dropping = self.drops.contains_key(&repo.name);
                let act = match (dropping, self.confirm.as_ref() == Some(&repo.name)) {
                    (true, _) => RepoAct::Keep,
                    (false, true) => RepoAct::Confirm,
                    (false, false) => RepoAct::Drop,
                };

                RepoRow {
                    name: repo.name.clone(),
                    on_github: if dropping {
                        "Will be dropped".to_owned()
                    } else {
                        on_github(repo)
                    },
                    moved: repo.github == RepoOnGithub::Moved,
                    dropping,
                    shell: match repo.shell.as_str() {
                        "" => "none".to_owned(),
                        shell => plain(shell),
                    },
                    shell_from: shell_from(repo),
                    workspaces: repo.workspaces.join(", "),
                    act,
                }
            })
            .collect()
    }

    /// The first repo registered twice, naming the entry a redirect leaves behind, else the later one.
    pub(crate) fn duplicate(&self, repos: &[RegisteredRepo]) -> Option<Duplicate> {
        let kept: Vec<&RegisteredRepo> = repos
            .iter()
            .filter(|repo| !self.drops.contains_key(&repo.name))
            .collect();

        kept.iter().enumerate().find_map(|(at, first)| {
            let slug = effective_slug(first)?;
            let second = kept
                .iter()
                .skip(at.saturating_add(1))
                .find(|repo| effective_slug(repo).as_ref() == Some(&slug))?;
            let (stays, goes) = if first.moved_to.is_some() {
                (second, first)
            } else {
                (first, second)
            };
            let why = goes.moved_to.as_ref().map_or_else(
                || "Both point at the same GitHub repo".to_owned(),
                |to| format!("{} redirects to {} on GitHub", goes.name, plain(to)),
            );

            Some(Duplicate {
                title: format!("{} and {} are the same repo", goes.name, stays.name),
                detail: format!(
                    "{why}, so it is registered twice. You can probably drop {}.",
                    goes.name
                ),
                drop: goes.name.clone(),
            })
        })
    }

    /// The row button: drop, or take the drop back. A repo workspaces hold is asked about first.
    pub(crate) fn press(&mut self, repos: &[RegisteredRepo], name: &str) {
        let Some(repo) = repos.iter().find(|repo| repo.name == name) else {
            return;
        };
        let asked = self.confirm.take();

        if self.drops.remove(name).is_some() {
            return;
        }
        if !repo.workspaces.is_empty() && asked.as_deref() != Some(name) {
            self.confirm = Some(name.to_owned());
            return;
        }
        self.drops.insert(name.to_owned(), repo.workspaces.clone());
    }

    pub(crate) fn clear(&mut self) {
        self.drops.clear();
        self.confirm = None;
    }

    pub(crate) fn changes(&self) -> impl Iterator<Item = Value> + '_ {
        self.drops
            .iter()
            .map(|(repo, told)| json!({"key": "registered", "repo": repo, "value": told}))
    }
}
