//! What a check command checks, read from the programs it runs and their subcommands, never from any word on the line.

use crate::invocations::{Invocation, command_invocations};
use crate::split::split_command;
use crate::vocab::{Grammar, Vocabulary};

/// What a check is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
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

/// The words of a task or script name that say its kind, besides the providers'. Earlier rows win, so `test:visual` is
/// visual.
const WORDS: [(CheckKind, &[&str]); 10] = [
    (
        CheckKind::Budget,
        &["budget", "budgets", "arch", "architecture"],
    ),
    (
        CheckKind::Deps,
        &["deps", "dependencies", "unused", "deadcode"],
    ),
    (
        CheckKind::Visual,
        &["visual", "vrt", "screenshot", "screenshots", "shots"],
    ),
    (CheckKind::Docs, &["doc", "docs"]),
    (CheckKind::Codegen, &["codegen", "generate", "gen"]),
    (CheckKind::Format, &["fmt", "format", "nixfmt", "treefmt"]),
    (
        CheckKind::Typecheck,
        &["typecheck", "types", "mypy", "pyright"],
    ),
    (
        CheckKind::Lint,
        &["lint", "ruff", "shellcheck", "statix", "vet"],
    ),
    (
        CheckKind::Test,
        &["test", "tests", "pytest", "unittest", "spec", "e2e"],
    ),
    (CheckKind::Build, &["build", "compile", "bundle"]),
];

/// Programs that are one kind whatever their arguments, besides the providers'.
const PROGRAMS: [(CheckKind, &[&str]); 7] = [
    (CheckKind::Git, &["git"]),
    (CheckKind::Test, &["pytest", "rspec", "phpunit", "ctest"]),
    (CheckKind::Typecheck, &["mypy", "pyright"]),
    (CheckKind::Lint, &["shellcheck", "statix", "actionlint"]),
    (CheckKind::Format, &["nixfmt", "treefmt"]),
    (CheckKind::Codegen, &["protoc", "openapi-generator"]),
    (CheckKind::Docs, &["mdbook"]),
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

/// Runners whose arguments name the tasks they run, besides the providers'.
const TASK_RUNNERS: [&str; 8] = [
    "just", "make", "task", "mise", "gradle", "gradlew", "mvn", "mvnw",
];

fn runs_tasks(program: &str, vocabulary: Vocabulary) -> bool {
    TASK_RUNNERS.contains(&program) || vocabulary.is_task_runner(program)
}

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
pub fn kind_of_name(name: &str, vocabulary: Vocabulary) -> Option<CheckKind> {
    let lower = name
        .to_ascii_lowercase()
        .replace("type-check", "typecheck")
        .replace("type_check", "typecheck");
    let parts: Vec<&str> = lower
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .collect();

    WORDS
        .iter()
        .find(|(kind, words)| {
            parts
                .iter()
                .any(|part| words.contains(part) || vocabulary.has_word(*kind, part))
        })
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

/// The values of a target flag.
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

fn grammar_kind(grammar: &Grammar, args: &[String], vocabulary: Vocabulary) -> Option<CheckKind> {
    let mut words = positionals(args);
    let first = words.next()?;
    let named = |name: &str| kind_of_name(name, vocabulary);

    match *grammar {
        Grammar::Subcommands {
            kinds, delegates, ..
        } => match kinds.iter().find(|(word, _)| *word == first) {
            Some((_, kind)) => Some(*kind),
            None if delegates.contains(&first) => words.next().and_then(named),
            None => named(first),
        },
        Grammar::Targets { many, one, .. } => match first {
            word if many.contains(&word) => flagged_targets(args).find_map(named),
            // `project:target[:configuration]`
            word if word == one => words.next()?.split(':').nth(1).and_then(named),
            // `lint app`, `format:check`, `app:lint`
            target => named(target),
        },
    }
}

fn python_kind(args: &[String], vocabulary: Vocabulary) -> Option<CheckKind> {
    let mut words = positionals(args);

    match args.iter().skip_while(|word| *word != "-m").nth(1) {
        Some(module) => kind_of_name(module, vocabulary),
        None if words.next()?.ends_with("manage.py") => {
            words.next().and_then(|word| kind_of_name(word, vocabulary))
        }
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

/// The kind the built-in tables and the providers' give one invocation.
fn built_in(call: &Invocation, vocabulary: Vocabulary) -> Option<CheckKind> {
    let program = call.program.as_str();
    let args = call.args.as_slice();
    let named = |name: &str| kind_of_name(name, vocabulary);

    if call.is_package_script
        && let Some(kind) = named(program)
    {
        return Some(kind);
    }

    if let Some(grammar) = vocabulary.grammar(program) {
        return grammar_kind(grammar, args, vocabulary);
    }

    let first = || positionals(args).next();

    match program {
        "go" => match first()? {
            "vet" => Some(CheckKind::Lint),
            "mod" => Some(CheckKind::Deps),
            other => named(other),
        },
        "ruff" | "biome" => Some(match first() {
            Some("format") => CheckKind::Format,
            _ => CheckKind::Lint,
        }),
        "buf" | "nix" | "dotnet" | "mix" | "swift" | "deno" => first().and_then(named),
        "node" => args
            .iter()
            .any(|word| word == "--test")
            .then_some(CheckKind::Test),
        "python" | "python3" => python_kind(args, vocabulary),
        _ if ONE_TASK_RUNNERS.contains(&program) => task_of(call).and_then(named),
        _ if runs_tasks(program, vocabulary) => positionals(args).find_map(named),
        _ => PROGRAMS
            .iter()
            .find(|(_, programs)| programs.contains(&program))
            .map(|(kind, _)| *kind)
            .or_else(|| vocabulary.program_kind(program))
            .or_else(|| named(program)),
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
fn mapped(
    call: &Invocation,
    recipes: &[(String, CheckKind)],
    vocabulary: Vocabulary,
) -> Option<CheckKind> {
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
    } else if runs_tasks(&call.program, vocabulary) {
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
pub fn check_kind(
    command: &str,
    recipes: &[(String, CheckKind)],
    vocabulary: Vocabulary,
) -> CheckKind {
    let kinds: Vec<CheckKind> = command_invocations(command, vocabulary)
        .into_iter()
        .chain(shell_files(command))
        .filter(|call| !call.program.starts_with('-'))
        .filter_map(|call| {
            mapped(&call, recipes, vocabulary).or_else(|| {
                let call = launched(&call).unwrap_or(call);

                mapped(&call, recipes, vocabulary).or_else(|| built_in(&call, vocabulary))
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
