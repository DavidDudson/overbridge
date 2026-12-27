//! What a check command checks, read from the programs it runs and their subcommands, never from any word on the line.

use crate::invocations::{Invocation, command_invocations};
use crate::split::split_command;

/// What a check is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    Test,
    Lint,
    Typecheck,
    Format,
    Build,
    /// Size and architecture budgets.
    Budget,
    /// Dependency and dead-code checks.
    Deps,
    Visual,
    Docs,
    Codegen,
    Git,
    Other,
}

impl CheckKind {
    const ALL: [Self; 12] = [
        Self::Test,
        Self::Lint,
        Self::Typecheck,
        Self::Format,
        Self::Build,
        Self::Budget,
        Self::Deps,
        Self::Visual,
        Self::Docs,
        Self::Codegen,
        Self::Git,
        Self::Other,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Lint => "lint",
            Self::Typecheck => "typecheck",
            Self::Format => "format",
            Self::Build => "build",
            Self::Budget => "budget",
            Self::Deps => "deps",
            Self::Visual => "visual",
            Self::Docs => "docs",
            Self::Codegen => "codegen",
            Self::Git => "git",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// The words of a task or script name that say its kind. Earlier rows win, so `test:visual` is visual.
const WORDS: [(CheckKind, &[&str]); 10] = [
    (
        CheckKind::Budget,
        &["budget", "budgets", "arch", "architecture"],
    ),
    (
        CheckKind::Deps,
        &[
            "deps",
            "dependencies",
            "unused",
            "deadcode",
            "knip",
            "depcheck",
            "udeps",
            "machete",
        ],
    ),
    (
        CheckKind::Visual,
        &["visual", "vrt", "screenshot", "screenshots", "shots"],
    ),
    (CheckKind::Docs, &["doc", "docs"]),
    (CheckKind::Codegen, &["codegen", "generate", "gen"]),
    (
        CheckKind::Format,
        &[
            "fmt", "format", "prettier", "rustfmt", "nixfmt", "treefmt", "oxfmt",
        ],
    ),
    (
        CheckKind::Typecheck,
        &["typecheck", "types", "tsc", "mypy", "pyright"],
    ),
    (
        CheckKind::Lint,
        &[
            "lint",
            "eslint",
            "oxlint",
            "clippy",
            "ruff",
            "biome",
            "shellcheck",
            "statix",
        ],
    ),
    (
        CheckKind::Test,
        &[
            "test", "tests", "vitest", "jest", "pytest", "nextest", "spec", "e2e",
        ],
    ),
    (CheckKind::Build, &["build", "compile", "bundle"]),
];

/// Programs that are one kind whatever their arguments.
const PROGRAMS: [(CheckKind, &[&str]); 11] = [
    (CheckKind::Git, &["git", "gh"]),
    (
        CheckKind::Test,
        &[
            "vitest",
            "jest",
            "pytest",
            "mocha",
            "playwright",
            "bun test",
        ],
    ),
    (
        CheckKind::Typecheck,
        &["tsc", "vue-tsc", "svelte-check", "mypy", "pyright"],
    ),
    (
        CheckKind::Lint,
        &["eslint", "oxlint", "shellcheck", "statix", "actionlint"],
    ),
    (
        CheckKind::Format,
        &["prettier", "oxfmt", "rustfmt", "nixfmt", "treefmt"],
    ),
    (CheckKind::Build, &["webpack", "vite", "rollup", "esbuild"]),
    (CheckKind::Budget, &["depcruise", "dependency-cruiser"]),
    (CheckKind::Deps, &["knip", "depcheck", "ts-prune"]),
    (CheckKind::Docs, &["typedoc", "mdbook", "rustdoc"]),
    (
        CheckKind::Codegen,
        &["protoc", "graphql-codegen", "openapi-generator"],
    ),
    (CheckKind::Visual, &["backstop"]),
];

/// Runners whose arguments name the tasks they run.
const TASK_RUNNERS: [&str; 5] = ["just", "make", "task", "turbo", "mise"];

/// Flags of a runner or tool that take the next word as their value.
const VALUE_FLAGS: [&str; 15] = [
    "-C",
    "-f",
    "-d",
    "-j",
    "--justfile",
    "--working-directory",
    "--directory",
    "--file",
    "--filter",
    "--cwd",
    "--config",
    "--manifest-path",
    "--color",
    "--set",
    "-Z",
];

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];

/// The kind a task, script or CI job name says it is.
#[must_use]
pub fn kind_of_name(name: &str) -> Option<CheckKind> {
    let lower = name.to_ascii_lowercase().replace("type-check", "typecheck");
    let parts: Vec<&str> = lower
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .collect();

    WORDS
        .iter()
        .find(|(_, words)| parts.iter().any(|part| words.contains(part)))
        .map(|(kind, _)| *kind)
}

/// The words that are not flags, a flag's value, a toolchain or an assignment.
fn positionals(args: &[String]) -> impl Iterator<Item = &str> {
    args.iter()
        .scan(false, |value, word| {
            let skip = std::mem::replace(value, VALUE_FLAGS.contains(&word.as_str()));

            Some((!skip && !word.starts_with(['-', '+']) && !word.contains('=')).then_some(word))
        })
        .flatten()
        .map(String::as_str)
}

/// The values of nx's target flag.
fn flagged_targets(args: &[String]) -> impl Iterator<Item = &str> {
    args.iter()
        .enumerate()
        .filter_map(|(at, word)| match word.split_once('=') {
            Some(("-t" | "--target" | "--targets", value)) => Some(value),
            None if ["-t", "--target", "--targets"].contains(&word.as_str()) => {
                args.get(at.saturating_add(1)).map(String::as_str)
            }
            _ => None,
        })
        .flat_map(|targets| targets.split(','))
}

fn nx_kind(args: &[String]) -> Option<CheckKind> {
    let mut words = positionals(args);

    match words.next()? {
        "affected" | "run-many" => flagged_targets(args).find_map(kind_of_name),
        // `project:target[:configuration]`
        "run" => words.next()?.split(':').nth(1).and_then(kind_of_name),
        // `lint app`, `format:check`, `app:lint`
        target => kind_of_name(target),
    }
}

fn cargo_kind(args: &[String]) -> Option<CheckKind> {
    let mut words = positionals(args);

    match words.next()? {
        "test" | "t" | "nextest" => Some(CheckKind::Test),
        "clippy" => Some(CheckKind::Lint),
        "check" | "c" => Some(CheckKind::Typecheck),
        "fmt" => Some(CheckKind::Format),
        "build" | "b" => Some(CheckKind::Build),
        "doc" => Some(CheckKind::Docs),
        "deny" | "udeps" | "machete" | "audit" => Some(CheckKind::Deps),
        "xtask" => words.next().and_then(kind_of_name),
        other => kind_of_name(other),
    }
}

/// The kind the built-in tables give one invocation.
fn built_in(call: &Invocation) -> Option<CheckKind> {
    let program = call.program.as_str();
    let args = call.args.as_slice();

    if call.is_package_script {
        return kind_of_name(program);
    }

    let first = || positionals(args).next();

    match program {
        "cargo" => cargo_kind(args),
        "nx" => nx_kind(args),
        "go" => match first()? {
            "vet" => Some(CheckKind::Lint),
            "mod" => Some(CheckKind::Deps),
            other => kind_of_name(other),
        },
        "ruff" | "biome" => Some(match first() {
            Some("format") => CheckKind::Format,
            _ => CheckKind::Lint,
        }),
        "buf" | "nix" | "ng" => first().and_then(kind_of_name),
        "python" | "python3" => args
            .iter()
            .skip_while(|word| *word != "-m")
            .nth(1)
            .and_then(|module| kind_of_name(module)),
        _ if TASK_RUNNERS.contains(&program) => positionals(args).find_map(kind_of_name),
        _ => PROGRAMS
            .iter()
            .find(|(_, programs)| programs.contains(&program))
            .map(|(kind, _)| *kind)
            .or_else(|| kind_of_name(program)),
    }
}

/// The repo's own kind for an invocation: the longest key that leads its words or names its task.
fn mapped(call: &Invocation, recipes: &[(String, CheckKind)]) -> Option<CheckKind> {
    let words: Vec<&str> = std::iter::once(call.program.as_str())
        .chain(call.args.iter().map(String::as_str))
        .collect();
    let through: Vec<&str> = call
        .manager
        .as_deref()
        .into_iter()
        .chain(words.iter().copied())
        .collect();
    let task = if call.is_package_script {
        Some(call.program.as_str())
    } else if TASK_RUNNERS.contains(&call.program.as_str()) {
        positionals(&call.args).find(|word| *word != "run")
    } else {
        None
    };

    recipes
        .iter()
        .filter(|(key, _)| {
            let key: Vec<&str> = key.split_whitespace().collect();

            !key.is_empty()
                && (words.starts_with(&key)
                    || through.starts_with(&key)
                    || task.is_some_and(|task| key == [task]))
        })
        .max_by_key(|(key, _)| key.split_whitespace().count())
        .map(|(_, kind)| *kind)
}

/// The script a shell runs from a file, which [`command_invocations`] does not unwrap.
fn shell_file(command: &str) -> Option<Invocation> {
    let words = split_command(command).ok()?.into_iter().next()?;
    let mut words = words.into_iter().skip_while(|word| word.contains('='));

    if !SHELLS.contains(&words.next()?.as_str()) {
        return None;
    }

    let script = words.find(|word| !word.starts_with('-'))?;

    Some(Invocation {
        program: script.rsplit('/').next()?.to_owned(),
        args: words.collect(),
        ..Invocation::default()
    })
}

/// What `command` checks. `recipes` is the repo's own map of command words or task names to kinds, which wins over the
/// built-in tables.
#[must_use]
pub fn check_kind(command: &str, recipes: &[(String, CheckKind)]) -> CheckKind {
    let calls = command_invocations(command);
    let calls = if calls.is_empty() {
        shell_file(command).into_iter().collect()
    } else {
        calls
    };

    calls
        .iter()
        .filter(|call| !call.program.starts_with('-'))
        .find_map(|call| mapped(call, recipes).or_else(|| built_in(call)))
        .unwrap_or(CheckKind::Other)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("cargo nextest run -p ob-check build_it", CheckKind::Test)]
    #[case("cargo test -p ob-budget lint", CheckKind::Test)]
    #[case(
        "RUST_LOG=1 nix develop -c cargo clippy --all-targets",
        CheckKind::Lint
    )]
    #[case("env A=1 timeout 60 cargo +nightly check", CheckKind::Typecheck)]
    #[case("cargo xtask budget", CheckKind::Budget)]
    #[case("just rust-budget", CheckKind::Budget)]
    #[case("cargo machete", CheckKind::Deps)]
    #[case("pnpm knip", CheckKind::Deps)]
    #[case("pnpm run test:visual", CheckKind::Visual)]
    #[case("bash .github/scripts/docs-allowlist.sh", CheckKind::Docs)]
    #[case("npm run codegen", CheckKind::Codegen)]
    #[case("nx affected -t lint --base=origin/main", CheckKind::Lint)]
    #[case("nx run web:test", CheckKind::Test)]
    #[case("nx run-many -t test,lint -p web", CheckKind::Test)]
    #[case("nx format:check --base=origin/main", CheckKind::Format)]
    #[case("bash -c 'cargo doc'", CheckKind::Docs)]
    #[case("pnpm exec vitest run a.spec.ts", CheckKind::Test)]
    #[case("prettier --check docs", CheckKind::Format)]
    #[case("rg build src", CheckKind::Other)]
    #[case("echo test", CheckKind::Other)]
    #[case("just check", CheckKind::Other)]
    #[case("git status", CheckKind::Git)]
    fn the_program_and_subcommand_decide(#[case] command: &str, #[case] kind: CheckKind) {
        assert_eq!(check_kind(command, &[]), kind);
    }

    #[rstest]
    #[case("just check", CheckKind::Lint)]
    #[case("devenv shell -- just check", CheckKind::Lint)]
    #[case("just check-gui", CheckKind::Visual)]
    #[case("pnpm check", CheckKind::Format)]
    #[case("cargo test -p ob-gui", CheckKind::Visual)]
    #[case("cargo test -p ob-state", CheckKind::Test)]
    fn a_repo_maps_its_own_recipes(#[case] command: &str, #[case] kind: CheckKind) {
        let recipes = [
            ("just check".to_owned(), CheckKind::Lint),
            ("check-gui".to_owned(), CheckKind::Visual),
            ("pnpm check".to_owned(), CheckKind::Format),
            ("check".to_owned(), CheckKind::Test),
            ("cargo test -p ob-gui".to_owned(), CheckKind::Visual),
        ];

        assert_eq!(check_kind(command, &recipes), kind);
    }
}
