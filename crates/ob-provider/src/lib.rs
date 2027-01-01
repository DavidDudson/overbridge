//! What a provider is, as data: the engine reads descriptors from a [`Registry`] and never names a provider itself.
//! `ob`, `obd` and `ob-hook` each build their own list, in the order output must follow.

mod activate;
mod offer;

pub use activate::{Activation, Evidence, Overrides, Source, activate};
pub use offer::{disabled_skills, withheld_tools};

use ob_lang::Languages;
use ob_section::SectionInfo;
use ob_shellview::{ToolFacts, Vocabulary};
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

/// How the check queue fills an environment variable of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnvValue {
    Fixed(&'static str),
    /// The run's worker cap.
    Threads,
    /// A cache folder of this name shared per repo, unless the caller set the variable.
    CacheDir(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EnvVar {
    pub name: &'static str,
    pub value: EnvValue,
}

/// A language server offered when the config lists none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LspServer {
    pub lang: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub root_markers: &'static [&'static str],
    pub extensions: &'static [&'static str],
    pub outermost_root: bool,
    pub ready_after_handshake: bool,
    /// (extension, LSP language id) where the id is not `lang`.
    pub language_ids: &'static [(&'static str, &'static str)],
    /// JSON.
    pub init_options: Option<&'static str>,
}

/// A hooks folder of this name holding `marker` only forwards: the hook scripts are in its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HookShim {
    pub dir: &'static str,
    pub marker: &'static str,
}

/// A tool that runs over staged files, and how to run it over the branch instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StagedRunner {
    pub program: &'static str,
    /// The installed package's manifest, relative to the worktree.
    pub manifest: &'static str,
    /// The first version that `run` works with.
    pub min_version: [u64; 3],
    /// `{base}` is the ref the branch is compared with.
    pub run: &'static str,
}

/// A framework that marks the hook scripts it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GeneratedHook {
    pub mark: &'static str,
    /// The script line prefix naming the interpreter.
    pub interpreter_key: &'static str,
    /// The Python-style module the interpreter runs with `-m`.
    pub module: &'static str,
    pub program: &'static str,
    /// Arguments of the run over the branch; `{base}` is the ref it is compared with.
    pub run_args: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HookFramework {
    /// Scripts a hook only sources to set itself up.
    pub setup_scripts: &'static [&'static str],
    pub shim: Option<HookShim>,
    pub staged: Option<StagedRunner>,
    pub generated: Option<GeneratedHook>,
}

impl HookFramework {
    pub const NONE: Self = Self {
        setup_scripts: &[],
        shim: None,
        staged: None,
        generated: None,
    };
}

/// A program the guard sends through the check queue unless the root lists its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CheckedProgram {
    /// Its place in the default list: the first listed program a call runs is the one named.
    pub at: u8,
    pub program: &'static str,
}

/// What the engine may read without running provider code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub programs: &'static [&'static str],
    /// MCP tools that are of no use without the provider.
    pub tools: &'static [&'static str],
    /// Plugin skills that are of no use without the provider.
    pub skills: &'static [&'static str],
    /// Programs that compile, bundle or run a test suite.
    pub heavy_programs: &'static [&'static str],
    /// Heavy only as a running process: helpers no one types.
    pub heavy_processes: &'static [&'static str],
    pub check_env: &'static [EnvVar],
    pub lsp_servers: &'static [LspServer],
    /// Globs of test, mock, fixture and story files.
    pub test_globs: &'static [&'static str],
    /// Globs of the files others build against: manifests and CI workflows.
    pub contract_globs: &'static [&'static str],
    pub hook_frameworks: &'static [HookFramework],
    pub require_check: &'static [CheckedProgram],
    pub tool_names: ToolFacts,
    /// Lowercase names of bot reviewers that the guard refuses a hand-written review request for.
    pub bot_reviewers: &'static [&'static str],
}

impl Facts {
    pub const NONE: Self = Self {
        programs: &[],
        tools: &[],
        skills: &[],
        heavy_programs: &[],
        heavy_processes: &[],
        check_env: &[],
        lsp_servers: &[],
        test_globs: &[],
        contract_globs: &[],
        hook_frameworks: &[],
        require_check: &[],
        tool_names: ToolFacts::NONE,
        bot_reviewers: &[],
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

/// Providers in registration order, with their tool names. Build one with [`registry!`], which keeps the two in step.
#[derive(Debug, Clone, Copy)]
pub struct Registry {
    providers: &'static [Provider],
    tools: &'static [ToolFacts],
    diff: Languages,
}

/// The [`Registry`] of the listed providers.
#[macro_export]
macro_rules! registry {
    ($($provider:expr),* $(,)?) => {
        $crate::Registry::new(&[$($provider),*], &[$($provider.facts.tool_names),*])
    };
}

impl Registry {
    #[doc(hidden)]
    #[must_use]
    pub const fn new(providers: &'static [Provider], tools: &'static [ToolFacts]) -> Self {
        Self {
            providers,
            tools,
            diff: Languages::NONE,
        }
    }

    /// The same registry, reading diffs with these languages.
    #[must_use]
    pub const fn with_diff(self, diff: Languages) -> Self {
        Self { diff, ..self }
    }

    #[must_use]
    pub const fn diff(self) -> Languages {
        self.diff
    }

    #[must_use]
    pub const fn providers(self) -> &'static [Provider] {
        self.providers
    }

    /// Every registered provider's tool names, active or not, so detection removes no refusal.
    #[must_use]
    pub const fn vocabulary(self) -> Vocabulary {
        Vocabulary::new(self.tools)
    }

    fn facts<Item>(
        self,
        pick: fn(&'static Facts) -> &'static [Item],
    ) -> impl Iterator<Item = &'static Item> {
        self.providers
            .iter()
            .flat_map(move |provider| pick(&provider.facts))
    }

    pub fn heavy_programs(self) -> impl Iterator<Item = &'static str> {
        self.facts(|facts| facts.heavy_programs).copied()
    }

    pub fn heavy_processes(self) -> impl Iterator<Item = &'static str> {
        self.facts(|facts| facts.heavy_processes).copied()
    }

    pub fn check_env(self) -> impl Iterator<Item = &'static EnvVar> {
        self.facts(|facts| facts.check_env)
    }

    pub fn lsp_servers(self) -> impl Iterator<Item = &'static LspServer> {
        self.facts(|facts| facts.lsp_servers)
    }

    pub fn test_globs(self) -> impl Iterator<Item = &'static str> {
        self.facts(|facts| facts.test_globs).copied()
    }

    pub fn contract_globs(self) -> impl Iterator<Item = &'static str> {
        self.facts(|facts| facts.contract_globs).copied()
    }

    pub fn hook_frameworks(self) -> impl Iterator<Item = &'static HookFramework> {
        self.facts(|facts| facts.hook_frameworks)
    }

    /// The default `guard.require-check`: every registered provider's, active or not, so detection removes no refusal.
    #[must_use]
    pub fn require_check(self) -> Vec<&'static str> {
        let mut listed: Vec<_> = self.facts(|facts| facts.require_check).collect();
        listed.sort_by_key(|checked| checked.at);

        listed.into_iter().map(|checked| checked.program).collect()
    }

    pub fn bot_reviewers(self) -> impl Iterator<Item = &'static str> {
        self.facts(|facts| facts.bot_reviewers).copied()
    }

    /// The config sections the providers own, in registration order.
    pub fn sections(self) -> impl Iterator<Item = SectionInfo> {
        self.providers
            .iter()
            .filter_map(|provider| provider.section)
    }

    /// # Errors
    /// The first [`Defect`] in registration order.
    pub fn check(self) -> Result<(), Defect> {
        self.providers
            .iter()
            .enumerate()
            .try_for_each(|(index, provider)| {
                let earlier = self.providers.get(..index).unwrap_or_default();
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
            assert_eq!(Registry::new(providers, &[]).check(), want);
        }
    }
}
