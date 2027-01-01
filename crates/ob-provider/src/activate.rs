//! Which providers a project uses: a declared config value, then the root's override, the repo's, what the project
//! shows, then off.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Kind, Marker, Provider, Registry};

/// What a project shows. Reading it must run nothing the project chose.
pub trait Evidence {
    /// Whether a file matches the glob, relative to the repo root.
    fn has_file(&self, glob: &str) -> bool;
    fn has_dependency(&self, name: &str) -> bool;
    fn has_remote_host(&self, host: &str) -> bool;
    /// The value the config gives `key`; none when it is not declared.
    fn setting(&self, key: &str) -> Option<&str>;
}

/// The `providers.<id>.enabled` entries, by who wrote them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    pub root: BTreeMap<String, bool>,
    pub repo: BTreeMap<String, bool>,
}

/// What decided an [`Activation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// A config value that names the provider, or another of its kind.
    Declared,
    Root,
    Repo,
    Detected,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Activation {
    pub id: &'static str,
    pub kind: Kind,
    pub active: bool,
    pub source: Source,
    /// The evidence, for a declared or detected provider.
    pub marker: Option<Marker>,
    /// The repo file tried to disable a provider only the root may disable.
    pub refused: bool,
}

/// A repo file never disables these, so a branch cannot drop a gate.
const fn is_gate(kind: Kind) -> bool {
    match kind {
        Kind::Review | Kind::Ci | Kind::Tickets => true,
        Kind::Language | Kind::Monorepo | Kind::Forge | Kind::Hooks => false,
    }
}

fn shows(evidence: &impl Evidence, marker: Marker) -> bool {
    match marker {
        Marker::File(glob) => evidence.has_file(glob),
        Marker::Dependency(name) => evidence.has_dependency(name),
        Marker::RemoteHost(host) => evidence.has_remote_host(host),
        Marker::ConfigKey(key) => evidence.setting(key).is_some(),
        Marker::Setting(key, value) => evidence.setting(key) == Some(value),
        // no evidence source reports logins, so this marker never matches
        Marker::BotLogin(_) => false,
    }
}

/// What a declared key says of a provider that marks it.
struct Declaration {
    /// The marker matching the declared value; none when the config names another.
    named: Option<Marker>,
}

fn declared(provider: &Provider, evidence: &impl Evidence) -> Option<Declaration> {
    let decides = provider
        .detect
        .iter()
        .any(|marker| matches!(marker, Marker::Setting(key, _) if evidence.setting(key).is_some()));

    decides.then(|| Declaration {
        named: provider
            .detect
            .iter()
            .copied()
            .find(|&marker| matches!(marker, Marker::Setting(..)) && shows(evidence, marker)),
    })
}

fn activation_of(
    provider: &Provider,
    evidence: &impl Evidence,
    overrides: &Overrides,
) -> Activation {
    let repo = overrides.repo.get(provider.id).copied();
    let refused = repo == Some(false) && is_gate(provider.kind);
    let repo = repo.filter(|_| !refused);
    let found = provider
        .detect
        .iter()
        .copied()
        .find(|&marker| shows(evidence, marker));

    let (active, source, marker) = match (
        declared(provider, evidence),
        overrides.root.get(provider.id),
        repo,
        found,
    ) {
        (Some(Declaration { named }), ..) => (named.is_some(), Source::Declared, named),
        (None, Some(&enabled), ..) => (enabled, Source::Root, None),
        (None, None, Some(enabled), _) => (enabled, Source::Repo, None),
        (None, None, None, Some(marker)) => (true, Source::Detected, Some(marker)),
        (None, None, None, None) => (false, Source::Default, None),
    };

    Activation {
        id: provider.id,
        kind: provider.kind,
        active,
        source,
        marker,
        refused,
    }
}

/// Every provider of `registry`, in registration order.
pub fn activate(
    registry: Registry,
    evidence: &impl Evidence,
    overrides: &Overrides,
) -> impl Iterator<Item = Activation> {
    registry
        .providers()
        .iter()
        .map(move |provider| activation_of(provider, evidence, overrides))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Facts;

    struct Project {
        file: bool,
        declared: Option<&'static str>,
    }

    impl Evidence for Project {
        fn has_file(&self, _: &str) -> bool {
            self.file
        }

        fn has_dependency(&self, _: &str) -> bool {
            false
        }

        fn has_remote_host(&self, _: &str) -> bool {
            false
        }

        fn setting(&self, _: &str) -> Option<&str> {
            self.declared
        }
    }

    const fn provider(kind: Kind, detect: &'static [Marker]) -> Provider {
        Provider {
            id: "p",
            kind,
            detect,
            requires: &[],
            section: None,
            facts: Facts::NONE,
        }
    }

    const BUILD: &[Provider] = &[provider(Kind::Monorepo, &[Marker::File("f")])];
    const GATE: &[Provider] = &[provider(Kind::Review, &[Marker::File("f")])];
    const TRACKER: &[Provider] = &[provider(Kind::Tickets, &[Marker::Setting("k", "p")])];

    #[test]
    fn precedence_is_declared_root_repo_detected_default() {
        use Source::{Declared, Default, Detected, Repo, Root};

        // providers, file present, declared value, root, repo => active, source, refused
        #[rustfmt::skip]
        let cases = [
            (BUILD, false, None, None, None, (false, Default, false)),
            (BUILD, true, None, None, None, (true, Detected, false)),
            (BUILD, true, None, None, Some(false), (false, Repo, false)),
            (BUILD, false, None, None, Some(true), (true, Repo, false)),
            (BUILD, false, None, Some(false), Some(true), (false, Root, false)),
            (GATE, true, None, None, Some(false), (true, Detected, true)),
            (GATE, false, None, None, Some(false), (false, Default, true)),
            (GATE, true, None, Some(false), None, (false, Root, false)),
            (TRACKER, false, Some("p"), Some(false), None, (true, Declared, false)),
            (TRACKER, false, Some("other"), Some(true), None, (false, Declared, false)),
        ];

        for (providers, file, declared, root, repo, want) in cases {
            let entry = |enabled: Option<bool>| {
                enabled
                    .map(|enabled| ("p".to_owned(), enabled))
                    .into_iter()
                    .collect()
            };
            let overrides = Overrides {
                root: entry(root),
                repo: entry(repo),
            };
            let got: Vec<_> = activate(
                Registry::new(providers, &[]),
                &Project { file, declared },
                &overrides,
            )
            .map(|found| (found.active, found.source, found.refused))
            .collect();

            assert_eq!(got, [want], "{file} {declared:?} {root:?} {repo:?}");
        }
    }
}
