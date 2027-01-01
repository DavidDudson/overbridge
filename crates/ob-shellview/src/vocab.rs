//! The tool names a provider owns, as data. The caller passes them in as a [`Vocabulary`]; this crate keeps only the
//! names no provider owns.

use serde::Serialize;

use crate::kind::CheckKind;

/// A program that installs packages and runs their scripts and binaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PackageManager {
    pub name: &'static str,
    /// Subcommands that run a package without installing it.
    pub runner_subcommands: &'static [&'static str],
    /// `workspace <name> <script>` runs a script in one package.
    pub has_workspace_subcommand: bool,
    /// `test` is the manager's own test runner, not a script.
    pub has_own_test_runner: bool,
}

/// How a program's arguments say what a check is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Grammar {
    /// The first word names the kind: from `kinds`, else by its own words.
    Subcommands {
        program: &'static str,
        kinds: &'static [(&'static str, CheckKind)],
        /// Words whose next word names the kind.
        delegates: &'static [&'static str],
    },
    /// `<many> -t <targets>`, `<one> project:target` or `<target>`.
    Targets {
        program: &'static str,
        many: &'static [&'static str],
        one: &'static str,
    },
}

impl Grammar {
    pub(crate) const fn program(&self) -> &'static str {
        match *self {
            Self::Subcommands { program, .. } | Self::Targets { program, .. } => program,
        }
    }
}

/// One provider's tool names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToolFacts {
    /// Programs that run a package without installing it.
    pub runners: &'static [&'static str],
    pub package_managers: &'static [PackageManager],
    /// Binaries a package manager runs by name, so they are no package script.
    pub package_binaries: &'static [&'static str],
    /// Programs whose next word is kept in a history pattern.
    pub subcommands: &'static [&'static str],
    /// (program, subcommands whose next word is kept too).
    pub second_level: &'static [(&'static str, &'static [&'static str])],
    /// Words of a task or script name that say its kind.
    pub kind_words: &'static [(CheckKind, &'static [&'static str])],
    /// Programs that are one kind whatever their arguments.
    pub kind_programs: &'static [(CheckKind, &'static [&'static str])],
    pub grammars: &'static [Grammar],
    /// Runners whose arguments name the tasks they run.
    pub task_runners: &'static [&'static str],
    /// Test runners whose arguments name spec files.
    pub spec_runners: &'static [&'static str],
    /// Programs that run the whole repo when nothing narrows them.
    pub whole_by_default: &'static [&'static str],
    /// Interpreters a request never runs.
    pub request_interpreters: &'static [&'static str],
    /// Programs that run code the repository defines, so a request never runs them.
    pub request_runners: &'static [&'static str],
    /// Runners a request refuses only from the next major release.
    pub request_runners_next: &'static [&'static str],
}

impl ToolFacts {
    pub const NONE: Self = Self {
        runners: &[],
        package_managers: &[],
        package_binaries: &[],
        subcommands: &[],
        second_level: &[],
        kind_words: &[],
        kind_programs: &[],
        grammars: &[],
        task_runners: &[],
        spec_runners: &[],
        whole_by_default: &[],
        request_interpreters: &[],
        request_runners: &[],
        request_runners_next: &[],
    };
}

/// The tool names of every registered provider, active or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vocabulary(&'static [ToolFacts]);

impl Vocabulary {
    #[must_use]
    pub const fn new(facts: &'static [ToolFacts]) -> Self {
        Self(facts)
    }

    fn each<Item>(
        self,
        pick: fn(&'static ToolFacts) -> &'static [Item],
    ) -> impl Iterator<Item = &'static Item> {
        self.0.iter().flat_map(pick)
    }

    pub(crate) fn is_runner(self, program: &str) -> bool {
        self.each(|facts| facts.runners)
            .any(|runner| *runner == program)
    }

    pub(crate) fn package_manager(self, program: &str) -> Option<&'static PackageManager> {
        self.each(|facts| facts.package_managers)
            .find(|manager| manager.name == program)
    }

    pub(crate) fn is_package_binary(self, name: &str) -> bool {
        self.each(|facts| facts.package_binaries)
            .any(|binary| *binary == name)
    }

    pub(crate) fn keeps_subcommand(self, program: &str) -> bool {
        self.each(|facts| facts.subcommands)
            .any(|kept| *kept == program)
    }

    pub(crate) fn second_level(self, program: &str) -> &'static [&'static str] {
        self.each(|facts| facts.second_level)
            .find(|(owner, _)| *owner == program)
            .map_or(&[], |(_, words)| words)
    }

    pub(crate) fn has_word(self, kind: CheckKind, word: &str) -> bool {
        self.each(|facts| facts.kind_words)
            .any(|(of, words)| *of == kind && words.contains(&word))
    }

    pub(crate) fn program_kind(self, program: &str) -> Option<CheckKind> {
        self.each(|facts| facts.kind_programs)
            .find(|(_, programs)| programs.contains(&program))
            .map(|(kind, _)| *kind)
    }

    pub(crate) fn grammar(self, program: &str) -> Option<&'static Grammar> {
        self.each(|facts| facts.grammars)
            .find(|grammar| grammar.program() == program)
    }

    pub(crate) fn is_task_runner(self, program: &str) -> bool {
        self.each(|facts| facts.task_runners)
            .any(|runner| *runner == program)
    }

    #[must_use]
    pub fn is_package_manager(self, program: &str) -> bool {
        self.package_manager(program).is_some()
    }

    /// A provider's program whose arguments name the tasks it runs.
    #[must_use]
    pub fn runs_named_tasks(self, program: &str) -> bool {
        self.is_task_runner(program)
            || matches!(self.grammar(program), Some(Grammar::Targets { .. }))
    }

    #[must_use]
    pub fn names_spec_files(self, program: &str) -> bool {
        self.each(|facts| facts.spec_runners)
            .any(|runner| *runner == program)
    }

    #[must_use]
    pub fn is_request_interpreter(self, program: &str) -> bool {
        self.each(|facts| facts.request_interpreters)
            .any(|known| *known == program)
    }

    #[must_use]
    pub fn is_request_runner(self, program: &str, next_major: bool) -> bool {
        self.each(|facts| facts.request_runners)
            .chain(
                self.each(|facts| facts.request_runners_next)
                    .filter(|_| next_major),
            )
            .any(|known| *known == program)
    }

    #[must_use]
    pub fn runs_whole_repo(self, program: &str) -> bool {
        self.each(|facts| facts.whole_by_default)
            .any(|known| *known == program)
    }
}
