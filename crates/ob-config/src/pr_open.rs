use ob_shellview::Vocabulary;
use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::risk::{Overrides, PR_OPEN};
use crate::{RootLayers, load_root_layers, registry, resolve_config};

/// How a new PR opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrOpen {
    #[default]
    Draft,
    Ready,
    /// A draft that is marked ready once its checks pass.
    ReadyOnGreen,
}

impl PrOpen {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Ready => "ready",
            Self::ReadyOnGreen => "ready-on-green",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Draft, Self::Ready, Self::ReadyOnGreen]
            .into_iter()
            .find(|mode| mode.name() == name)
    }
}

/// The setting for the repo of that folder name. A config that can't be read keeps the draft.
#[must_use]
pub fn pr_open(
    root: &Path,
    ws: Option<&str>,
    repo: Option<&str>,
    vocabulary: Vocabulary,
) -> PrOpen {
    let Ok(overrides) = Overrides::read(root, ws) else {
        return PrOpen::default();
    };
    if let Some(set) = overrides.word(PR_OPEN).and_then(PrOpen::from_name) {
        return set;
    }
    let Ok(layers) = load_root_layers(&root.join("config.yml"), vocabulary) else {
        return PrOpen::default();
    };
    let owner = registry(root)
        .into_iter()
        .find(|(name, _slug)| Some(name.as_str()) == repo)
        .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned));

    // No repo file layer: a checked-out branch must not open its own PR as ready.
    resolved(&layers, repo, owner.as_deref())
        .as_ref()
        .and_then(|found| found.pointer("/agent/prOpen"))
        .and_then(Value::as_str)
        .and_then(PrOpen::from_name)
        .unwrap_or_default()
}

/// The registered repos (`owner/repo`, lowercase) with `agent.auto-merge` on. None when the config can't be read.
#[must_use]
pub fn auto_merge_slugs(root: &Path, vocabulary: Vocabulary) -> BTreeSet<String> {
    let Ok(layers) = load_root_layers(&root.join("config.yml"), vocabulary) else {
        return BTreeSet::new();
    };

    registry(root)
        .into_iter()
        .filter(|(name, slug)| {
            let owner = slug.split('/').next();
            // No repo file layer: a checked-out branch must not turn on its own merging.
            resolved(&layers, Some(name), owner)
                .as_ref()
                .and_then(|found| found.pointer("/agent/autoMerge"))
                == Some(&Value::Bool(true))
        })
        .map(|(_name, slug)| slug)
        .collect()
}

fn resolved(layers: &RootLayers, repo: Option<&str>, owner: Option<&str>) -> Option<Value> {
    resolve_config(None, repo, layers.file(), layers, owner).ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const LAYERS: &str = "defaults:\n  agent:\n    pr-open: ready\nowners:\n  acme:\n    agent:\n      pr-open: ready-on-green\nrepos:\n  held:\n    agent:\n      pr-open: draft\n";

    #[rstest]
    #[case::unset("", "app", PrOpen::Draft)]
    #[case::global(LAYERS, "app", PrOpen::Ready)]
    #[case::owner(LAYERS, "theirs", PrOpen::ReadyOnGreen)]
    #[case::repo(LAYERS, "held", PrOpen::Draft)]
    #[case::unreadable("defaults: [", "app", PrOpen::Draft)]
    fn resolves_per_repo(#[case] config: &str, #[case] repo: &str, #[case] want: PrOpen) {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join("config.yml"), config).expect("config");
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.theirs]\nurl = \"git@github.com:acme/theirs.git\"\n",
        )
        .expect("repos");

        assert_eq!(
            pr_open(
                root.path(),
                None,
                Some(repo),
                ob_provider_all::PROVIDERS.vocabulary()
            ),
            want
        );
    }

    #[rstest]
    #[case::unset("", &[])]
    #[case::unreadable("defaults: [", &[])]
    #[case::one_repo("repos:\n  app:\n    agent:\n      auto-merge: true\n", &["me/app"])]
    #[case::owner_but_one("owners:\n  me:\n    agent:\n      auto-merge: true\nrepos:\n  app:\n    agent:\n      auto-merge: false\n", &["me/lib"])]
    fn lists_the_repos_with_auto_merge_on(#[case] config: &str, #[case] want: &[&str]) {
        let root = tempfile::tempdir().expect("tempdir");
        let repos = "[repos.app]\nurl = \"git@github.com:Me/app.git\"\n[repos.lib]\nurl = \"git@github.com:me/lib.git\"\n";
        std::fs::write(root.path().join("repos.toml"), repos).expect("repos");
        std::fs::write(root.path().join("config.yml"), config).expect("config");

        let found = auto_merge_slugs(root.path(), ob_provider_all::PROVIDERS.vocabulary());

        assert_eq!(found.iter().map(String::as_str).collect::<Vec<_>>(), want);
    }
}
