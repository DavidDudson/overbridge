//! What a provider is, as data: the engine reads descriptors from a [`Registry`] and never names a provider itself.
//! `ob`, `obd` and `ob-hook` each build their own list, in the order output must follow.

mod activate;
mod offer;

pub use activate::{Activation, Evidence, Overrides, Source, activate};
pub use offer::{disabled_skills, withheld_tools};

use ob_section::SectionInfo;
use serde::Serialize;

/// The capability a provider supplies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Language,
    Monorepo,
    Review,
    Ci,
    Tickets,
    Forge,
    Hooks,
}

/// One piece of evidence that a project uses a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Marker {
    /// A glob relative to the repo root.
    File(&'static str),
    /// A package or crate named in a manifest.
    Dependency(&'static str),
    RemoteHost(&'static str),
    ConfigKey(&'static str),
    /// A login seen commenting.
    BotLogin(&'static str),
    /// A config key with this value. A config that declares the key decides every provider that marks it.
    Setting(&'static str, &'static str),
}

/// What the engine may read without running provider code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub programs: &'static [&'static str],
    /// MCP tools that are of no use without the provider.
    pub tools: &'static [&'static str],
    /// Plugin skills that are of no use without the provider.
    pub skills: &'static [&'static str],
}

impl Facts {
    pub const NONE: Self = Self {
        programs: &[],
        tools: &[],
        skills: &[],
    };
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Provider {
    pub id: &'static str,
    pub kind: Kind,
    pub detect: &'static [Marker],
    /// Ids of providers listed earlier.
    pub requires: &'static [&'static str],
    #[serde(skip)]
    pub section: Option<SectionInfo>,
    pub facts: Facts,
}

/// Why a list is not a valid registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defect {
    Duplicate(&'static str),
    /// `requires` is neither listed nor listed before `id`.
    Unmet {
        id: &'static str,
        requires: &'static str,
    },
}

/// Providers in registration order.
#[derive(Debug, Clone, Copy)]
pub struct Registry(&'static [Provider]);

impl Registry {
    #[must_use]
    pub const fn new(providers: &'static [Provider]) -> Self {
        Self(providers)
    }

    #[must_use]
    pub const fn providers(self) -> &'static [Provider] {
        self.0
    }

    /// The config sections the providers own, in registration order.
    pub fn sections(self) -> impl Iterator<Item = SectionInfo> {
        self.0.iter().filter_map(|provider| provider.section)
    }

    /// # Errors
    /// The first [`Defect`] in registration order.
    pub fn check(self) -> Result<(), Defect> {
        self.0.iter().enumerate().try_for_each(|(index, provider)| {
            let earlier = self.0.get(..index).unwrap_or_default();
            let listed = |id: &str| earlier.iter().any(|other| other.id == id);

            if listed(provider.id) {
                return Err(Defect::Duplicate(provider.id));
            }

            provider
                .requires
                .iter()
                .find(|id| !listed(id))
                .map_or(Ok(()), |requires| {
                    Err(Defect::Unmet {
                        id: provider.id,
                        requires,
                    })
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn provider(id: &'static str, requires: &'static [&'static str]) -> Provider {
        Provider {
            id,
            kind: Kind::Language,
            detect: &[],
            requires,
            section: None,
            facts: Facts::NONE,
        }
    }

    #[test]
    fn check_refuses_a_duplicate_or_an_unmet_requirement() {
        const OK: &[Provider] = &[provider("a", &[]), provider("b", &["a"])];
        const DUPLICATE: &[Provider] = &[provider("a", &[]), provider("a", &[])];
        const LATE: &[Provider] = &[provider("b", &["a"]), provider("a", &[])];

        let cases = [
            (OK, Ok(())),
            (DUPLICATE, Err(Defect::Duplicate("a"))),
            (
                LATE,
                Err(Defect::Unmet {
                    id: "b",
                    requires: "a",
                }),
            ),
        ];

        for (providers, want) in cases {
            assert_eq!(Registry::new(providers).check(), want);
        }
    }
}
