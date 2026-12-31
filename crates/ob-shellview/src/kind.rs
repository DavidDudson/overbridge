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
        &["typecheck", "types", "tsc", "tsgo", "mypy", "pyright"],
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
            "stylelint",
            "vet",
        ],
    ),
    (
        CheckKind::Test,
        &[
            "test", "tests", "vitest", "jest", "pytest", "unittest", "nextest", "spec", "e2e",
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
            "rspec",
            "phpunit",
            "ctest",
        ],
    ),
    (
        CheckKind::Typecheck,
        &["tsc", "tsgo", "vue-tsc", "svelte-check", "mypy", "pyright"],
    ),
    (
        CheckKind::Lint,
        &[
            "eslint",
            "oxlint",
            "shellcheck",
            "statix",
            "actionlint",
            "stylelint",
        ],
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

/// Flags of a launcher that take the next word as their value.
const LAUNCHER_VALUE_FLAGS: [&str; 8] = [
    "--with",
    "--python",
    "-p",
    "--group",
    "--extra",
    "--project",
    "--directory",
    "--env-file",
];

/// Runners whose arguments name the tasks they run.
const TASK_RUNNERS: [&str; 9] = [
    "just", "make", "task", "turbo", "mise", "gradle", "gradlew", "mvn", "mvnw",
];

/// Runners whose words after the task are that task's arguments.
const ONE_TASK_RUNNERS: [&str; 2] = ["just", "mise"];

/// Programs that run another, with the subcommand that does it.
const LAUNCHERS: [(&str, Option<&str>); 5] = [
    ("uv", Some("run")),
    ("poetry", Some("run")),
    ("pipenv", Some("run")),
    ("bundle", Some("exec")),
    ("uvx", None),
];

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
    let lower = name
        .to_ascii_lowercase()
        .replace("type-check", "typecheck")
        .replace("type_check", "typecheck");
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

fn python_kind(args: &[String]) -> Option<CheckKind> {
    let mut words = positionals(args);

    match args.iter().skip_while(|word| *word != "-m").nth(1) {
        Some(module) => kind_of_name(module),
        None if words.next()?.ends_with("manage.py") => words.next().and_then(kind_of_name),
        None => None,
    }
}

fn task_of(call: &Invocation) -> Option<&str> {
    positionals(&call.args).find(|word| *word != "run")
}

fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The invocation a launcher such as `uv run` runs, else the call itself.
fn launched(call: &Invocation) -> Option<Invocation> {
    let (_, subcommand) = LAUNCHERS
        .iter()
        .find(|(program, _)| *program == call.program)?;
    let mut words = call.args.iter().scan(false, |value, word| {
        let skip = std::mem::replace(value, LAUNCHER_VALUE_FLAGS.contains(&word.as_str()));

        Some((!skip && !word.starts_with('-')).then_some(word))
    });
    let mut words = words.by_ref().flatten();

    if subcommand.is_some_and(|sub| words.next().map(String::as_str) != Some(sub)) {
        return None;
    }

    let program = words.next()?;
    let at = call
        .args
        .iter()
        .position(|word| std::ptr::eq(word, program))?;

    Some(Invocation {
        program: basename(program).to_owned(),
        args: call
            .args
            .iter()
            .skip(at.saturating_add(1))
            .cloned()
            .collect(),
        ..Invocation::default()
    })
}

/// The kind the built-in tables give one invocation.
fn built_in(call: &Invocation) -> Option<CheckKind> {
    let program = call.program.as_str();
    let args = call.args.as_slice();

    if call.is_package_script
        && let Some(kind) = kind_of_name(program)
    {
        return Some(kind);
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
        "buf" | "nix" | "ng" | "dotnet" | "mix" | "swift" | "deno" => {
            first().and_then(kind_of_name)
        }
        "node" => args
            .iter()
            .any(|word| word == "--test")
            .then_some(CheckKind::Test),
        "python" | "python3" => python_kind(args),
        _ if ONE_TASK_RUNNERS.contains(&program) => task_of(call).and_then(kind_of_name),
        _ if TASK_RUNNERS.contains(&program) => positionals(args).find_map(kind_of_name),
        _ => PROGRAMS
            .iter()
            .find(|(_, programs)| programs.contains(&program))
            .map(|(kind, _)| *kind)
            .or_else(|| kind_of_name(program)),
    }
}

/// A config key's words as an invocation spells them: no shell or `run`, and no folder on a script.
fn key_words<'a>(key: &'a str, call: &Invocation) -> Vec<&'a str> {
    let words: Vec<&str> = key.split_whitespace().collect();
    let words = match words.as_slice() {
        [shell, rest @ ..] if SHELLS.contains(shell) && !rest.is_empty() => rest,
        all => all,
    };

    match words {
        [manager, "run", rest @ ..] if call.is_package_script => std::iter::once(*manager)
            .chain(rest.iter().copied())
            .collect(),
        [program, rest @ ..] => std::iter::once(basename(program))
            .chain(rest.iter().copied())
            .collect(),
        [] => Vec::new(),
    }
}

/// The repo's own kind for an invocation: the longest key that leads its words or names its task.
fn mapped(call: &Invocation, recipes: &[(String, CheckKind)]) -> Option<CheckKind> {
    let words: Vec<&str> = std::iter::once(call.program.as_str())
        .chain(call.args.iter().map(String::as_str))
        .collect();
    let words_with_manager: Vec<&str> = call
        .manager
        .as_deref()
        .into_iter()
        .chain(words.iter().copied())
        .collect();
    let task = if call.is_package_script {
        Some(call.program.as_str())
    } else if TASK_RUNNERS.contains(&call.program.as_str()) {
        task_of(call)
    } else {
        None
    };

    recipes
        .iter()
        .filter(|(key, _)| {
            let key = key_words(key, call);

            !key.is_empty()
                && (words.starts_with(&key)
                    || words_with_manager.starts_with(&key)
                    || task.is_some_and(|task| key == [task]))
        })
        .max_by_key(|(key, _)| key.split_whitespace().count())
        .map(|(_, kind)| *kind)
}

/// The scripts shells run from a file, which [`command_invocations`] does not unwrap.
fn shell_files(command: &str) -> impl Iterator<Item = Invocation> {
    split_command(command)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|words| {
            let first = words.iter().position(|word| !word.contains('='))?;
            let wrapped = matches!(
                words.get(first)?.as_str(),
                "timeout" | "nice" | "nohup" | "time" | "env"
            );
            let at = words.iter().enumerate().position(|(at, word)| {
                SHELLS.contains(&word.as_str())
                    && (at == first
                        || wrapped
                        || at
                            .checked_sub(1)
                            .and_then(|before| words.get(before))
                            .is_some_and(|word| ["-c", "--", "--command"].contains(&word.as_str())))
            })?;
            let mut rest = words.into_iter().skip(at.saturating_add(1));
            let script = rest.find(|word| {
                !word.starts_with('-') || (!word.starts_with("--") && word.contains('c'))
            })?;

            (!script.starts_with('-')).then(|| Invocation {
                program: basename(&script).to_owned(),
                args: rest.collect(),
                ..Invocation::default()
            })
        })
}

/// What `command` checks. `recipes` is the repo's own map of command words or task names to kinds, which wins over the
/// built-in tables. In a chain a test wins, and git counts only when nothing else does.
#[must_use]
pub fn check_kind(command: &str, recipes: &[(String, CheckKind)]) -> CheckKind {
    let kinds: Vec<CheckKind> = command_invocations(command)
        .into_iter()
        .chain(shell_files(command))
        .filter(|call| !call.program.starts_with('-'))
        .filter_map(|call| {
            mapped(&call, recipes).or_else(|| {
                let call = launched(&call).unwrap_or(call);

                mapped(&call, recipes).or_else(|| built_in(&call))
            })
        })
        .collect();

    kinds
        .iter()
        .find(|kind| **kind == CheckKind::Test)
        .or_else(|| kinds.iter().find(|kind| **kind != CheckKind::Git))
        .or_else(|| kinds.first())
        .copied()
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
    #[case("tsgo --noEmit", CheckKind::Typecheck)]
    #[case("npm run type_check", CheckKind::Typecheck)]
    #[case("stylelint src/a.css", CheckKind::Lint)]
    #[case("just vet", CheckKind::Lint)]
    #[case("just check", CheckKind::Other)]
    #[case("git status", CheckKind::Git)]
    #[case("pnpm ng test", CheckKind::Test)]
    #[case("pnpm turbo run test", CheckKind::Test)]
    #[case("pnpm playwright test", CheckKind::Test)]
    #[case("uv run pytest", CheckKind::Test)]
    #[case("poetry run mypy .", CheckKind::Typecheck)]
    #[case("bundle exec rspec", CheckKind::Test)]
    #[case("./gradlew test", CheckKind::Test)]
    #[case("mvn -q test", CheckKind::Test)]
    #[case("dotnet test", CheckKind::Test)]
    #[case("deno test", CheckKind::Test)]
    #[case("node --test", CheckKind::Test)]
    #[case("python manage.py test", CheckKind::Test)]
    #[case("python -m unittest", CheckKind::Test)]
    #[case("just build && just test", CheckKind::Test)]
    #[case("git fetch && cargo clippy", CheckKind::Lint)]
    #[case("cd web && bash scripts/test.sh", CheckKind::Test)]
    #[case("nix develop -c bash scripts/lint.sh", CheckKind::Lint)]
    #[case("timeout 60 bash test.sh", CheckKind::Test)]
    #[case("echo bash test.sh", CheckKind::Other)]
    #[case("bash --norc test.sh", CheckKind::Test)]
    #[case("uv run --with rich pytest", CheckKind::Test)]
    #[case("just check crates/ob-docs", CheckKind::Other)]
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
    #[case("pnpm run verify", CheckKind::Docs)]
    #[case("bash scripts/ci.sh", CheckKind::Budget)]
    #[case("./scripts/ci.sh", CheckKind::Budget)]
    #[case("bundle exec rspec", CheckKind::Lint)]
    fn a_repo_maps_its_own_recipes(#[case] command: &str, #[case] kind: CheckKind) {
        let recipes = [
            ("just check".to_owned(), CheckKind::Lint),
            ("check-gui".to_owned(), CheckKind::Visual),
            ("pnpm check".to_owned(), CheckKind::Format),
            ("check".to_owned(), CheckKind::Test),
            ("cargo test -p ob-gui".to_owned(), CheckKind::Visual),
            ("pnpm run verify".to_owned(), CheckKind::Docs),
            ("bash scripts/ci.sh".to_owned(), CheckKind::Budget),
            ("bundle exec rspec".to_owned(), CheckKind::Lint),
        ];

        assert_eq!(check_kind(command, &recipes), kind);
    }
}
