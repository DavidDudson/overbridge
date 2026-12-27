//! `GET /view/repos`: every registered repo with its default branch's last CI read.

use std::collections::BTreeMap;

use ob_proto::gui::{MainCi, MainCiState, Repo, RepoState, Repos};
use serde::Deserialize;

use crate::sidebar::{MAINS_FRESH_MS, MainsIn};

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    /// By repo name, its GitHub slug when it has one.
    pub registry: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub mains: Option<MainsIn>,
    pub now: u64,
}

/// A repo that was not read says why, so it never passes for a green one.
#[must_use]
pub fn repos(input: Input) -> Repos {
    let fresh = input
        .mains
        .as_ref()
        .filter(|read| input.now.saturating_sub(read.at) <= MAINS_FRESH_MS);
    let rows: Option<BTreeMap<&str, (&MainCi, u64)>> = fresh.map(|read| {
        read.repos
            .iter()
            .chain(&read.others)
            .map(|main| (main.repo.as_str(), (main, read.at)))
            .collect()
    });

    let bare = fresh.map_or_else(Vec::new, |read| read.bare.clone());

    Repos {
        repos: input
            .registry
            .into_iter()
            .map(|(repo, slug)| {
                let found = rows.as_ref().map(|rows| rows.get(repo.as_str()).copied());
                let (state, main) = match (slug, found) {
                    (None, _) => (RepoState::NoGithub, None),
                    (Some(_), Some(None)) if bare.contains(&repo) => (RepoState::NoCi, None),
                    (Some(_), None | Some(None)) => (RepoState::NotRead, None),
                    (Some(_), Some(Some((main, at)))) => read_of(main, at),
                };

                Repo { repo, state, main }
            })
            .collect(),
    }
}

fn read_of(main: &MainCi, at: u64) -> (RepoState, Option<MainCi>) {
    let state = match main.state {
        MainCiState::Passing => RepoState::Passing,
        MainCiState::Failing => RepoState::Failing,
        MainCiState::Running => RepoState::Running,
        MainCiState::Unknown => return (RepoState::NotRead, None),
    };
    let main = MainCi {
        at: Some(at),
        ..main.clone()
    };

    (state, Some(main))
}
