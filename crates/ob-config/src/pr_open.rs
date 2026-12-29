use std::path::Path;

use serde_json::Value;

use crate::{load_root_layers, registry, resolve_config};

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
pub fn pr_open(root: &Path, repo: Option<&str>) -> PrOpen {
    let Ok(layers) = load_root_layers(&root.join("config.yml")) else {
        return PrOpen::default();
    };
    let owner = registry(root)
        .into_iter()
        .find(|(name, _slug)| Some(name.as_str()) == repo)
        .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned));

    // No repo file layer: a checked-out branch must not open its own PR as ready.
    resolve_config(None, repo, layers.file(), &layers, owner.as_deref())
        .ok()
        .as_ref()
        .and_then(|found| found.pointer("/agent/prOpen"))
        .and_then(Value::as_str)
        .and_then(PrOpen::from_name)
        .unwrap_or_default()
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

        assert_eq!(pr_open(root.path(), Some(repo)), want);
    }
}
