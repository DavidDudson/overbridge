//! `GET /view/repos`: every registered repo with its default branch's last CI read.

use std::collections::BTreeMap;

use ob_proto::gui::{MainCi, MainCiState, Repo, RepoRelease, RepoState, Repos, Unreleased};
use serde::Deserialize;

use crate::sidebar::{MAINS_FRESH_MS, MainsIn};

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    /// By repo name, its GitHub slug when it has one.
    pub registry: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub mains: Option<MainsIn>,
    #[serde(default)]
    pub releases: Option<ReleasesIn>,
    /// By repo name, the workspace whose agent fixes its main.
    #[serde(default)]
    pub fixes: BTreeMap<String, String>,
    pub now: u64,
}

/// `<meta>/unreleased.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleasesIn {
    pub at: u64,
    pub repos: Vec<ReleaseIn>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseIn {
    pub repo: String,
    pub stale_after_ms: u64,
    #[serde(flatten)]
    pub read: RepoRelease,
}

/// An old read says nothing about what is out, so only the fact that the repo releases stays.
pub(crate) fn release_of(
    repo: &str,
    releases: Option<&ReleasesIn>,
    now: u64,
) -> Option<RepoRelease> {
    let read = releases?;
    let row = read.repos.iter().find(|row| row.repo == repo)?;

    if now.saturating_sub(read.at) > MAINS_FRESH_MS {
        return Some(RepoRelease::default());
    }

    let flagged = |merges: &[Unreleased]| {
        merges
            .iter()
            .map(|merge| Unreleased {
                stale: now.saturating_sub(merge.at) > row.stale_after_ms,
                ..merge.clone()
            })
            .collect()
    };

    Some(RepoRelease {
        pending: row.read.pending.as_deref().map(flagged),
        ..row.read.clone()
    })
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

                let release = release_of(&repo, input.releases.as_ref(), input.now);

                Repo {
                    fix: input.fixes.get(&repo).cloned(),
                    repo,
                    state,
                    main,
                    release,
                }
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{ReleasesIn, release_of};

    #[test]
    fn a_merge_past_the_limit_is_stale_and_an_old_read_says_nothing() {
        let merge = |pr, at| json!({ "pr": pr, "title": "t", "url": "u", "at": at });
        let read: ReleasesIn = serde_json::from_value(json!({
            "at": 1_000_000,
            "repos": [{
                "repo": "app",
                "staleAfterMs": 500,
                "latest": "v1",
                "pending": [merge(1, 999_499), merge(2, 999_500)],
            }],
        }))
        .unwrap();
        let stale = |now| {
            release_of("app", Some(&read), now)
                .and_then(|release| release.pending)
                .map(|merges| merges.iter().map(|merge| merge.stale).collect::<Vec<_>>())
        };

        assert_eq!(
            (stale(1_000_000), stale(2_800_001)),
            (Some(vec![true, false]), None)
        );
    }
}
