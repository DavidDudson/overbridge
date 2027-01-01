//! Which diff each layer of a finished workspace is read from.

use std::collections::BTreeSet;

use ob_fs::outcome::{Layer as Recorded, Outcome};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// `slug` is absent when the record holds no address of the PR.
    Pr {
        number: u64,
        slug: Option<String>,
    },
    /// A branch kept with no PR.
    Branch(String),
    Unrecorded,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Layer {
    pub repo: String,
    pub source: Source,
}

impl Layer {
    /// The heading of its files: the repo with its PR or branch.
    #[must_use]
    pub fn label(&self) -> String {
        match &self.source {
            Source::Pr { number, .. } => format!("{} #{number}", self.repo),
            Source::Branch(branch) => format!("{} {branch}", self.repo),
            Source::Unrecorded => self.repo.clone(),
        }
    }
}

fn slug_of(url: &str) -> Option<String> {
    let mut parts = url.trim_end_matches('/').rsplit('/').skip(1);
    let ("pull", name, owner) = (parts.next()?, parts.next()?, parts.next()?) else {
        return None;
    };

    Some(format!("{owner}/{name}"))
}

fn source(layer: &Recorded) -> Option<Source> {
    match &layer.pr {
        Some(pr) if pr.number > 0 => Some(Source::Pr {
            number: pr.number,
            slug: pr.url.as_deref().and_then(slug_of),
        }),
        _ => (!layer.branch.is_empty()).then(|| Source::Branch(layer.branch.clone())),
    }
}

/// Every layer by repo, then pull request number. A held repo that recorded neither a PR nor a branch is listed too.
#[must_use]
pub fn layers(record: &Outcome) -> Vec<Layer> {
    let found: BTreeSet<Layer> = record
        .layers
        .values()
        .filter_map(|layer| {
            Some(Layer {
                repo: layer.repo.clone(),
                source: source(layer)?,
            })
        })
        .collect();
    let named: BTreeSet<&str> = found.iter().map(|layer| layer.repo.as_str()).collect();
    let missing: Vec<Layer> = record
        .end
        .iter()
        .flat_map(|end| &end.repos)
        .filter(|repo| !named.contains(repo.as_str()))
        .map(|repo| Layer {
            repo: repo.clone(),
            source: Source::Unrecorded,
        })
        .collect();
    let mut all: Vec<Layer> = found.into_iter().chain(missing).collect();
    all.sort();

    all
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn each_repo_and_stack_layer_is_listed_from_its_pr_or_branch() {
        let record: Outcome = serde_json::from_value(serde_json::json!({
            "layers": {
                "web@top": { "repo": "web", "branch": "top", "pr": { "number": 12, "url": "https://git.example.test/o/web/pull/12" } },
                "web@base": { "repo": "web", "branch": "base", "pr": { "number": 9 } },
                "app@kept": { "repo": "app", "branch": "kept" }
            },
            "end": { "at": 1, "cause": "rm", "repos": ["app", "docs", "web"] }
        }))
        .expect("a record");

        let read: Vec<(String, Source)> = layers(&record)
            .into_iter()
            .map(|layer| (layer.label(), layer.source))
            .collect();

        let pr = |number, slug: Option<&str>| Source::Pr {
            number,
            slug: slug.map(str::to_owned),
        };
        assert_eq!(
            read,
            [
                ("app kept".to_owned(), Source::Branch("kept".to_owned())),
                ("docs".to_owned(), Source::Unrecorded),
                ("web #9".to_owned(), pr(9, None)),
                ("web #12".to_owned(), pr(12, Some("o/web"))),
            ]
        );
    }
}
