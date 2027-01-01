//! The commands a shell command line runs, split into invocations and unwrapped from shells, env prefixes, package
//! runners
//! and wrappers such as `timeout`.

use std::sync::LazyLock;

use regress::Regex;

use crate::ast;
use crate::js::{is_match, is_ws, re, replace_with, trim};
use crate::vocab::{PackageManager, Vocabulary};

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];
const EXEC_SUBCOMMANDS: [&str; 3] = ["exec", "dlx", "x"];

/// Package manager flags that take the next word as their value (pnpm's `-w` is a switch, so it is not here).
const PM_VALUE_FLAGS: [&str; 7] = [
    "-C",
    "--dir",
    "--prefix",
    "--filter",
    "-F",
    "--cwd",
    "--workspace",
];

/// Programs whose `-c`/`--command`/`--run` value, or the words after `--`, is a command line.
pub(crate) const COMMAND_FLAG_PROGRAMS: [&str; 12] = [
    "ob",
    "nix",
    "nix-shell",
    "nix-develop",
    "devenv",
    "mise",
    "direnv",
    "overbridge",
    "asdf",
    "fnm",
    "volta",
    "proto",
];
pub(crate) const COMMAND_FLAGS: [&str; 3] = ["-c", "--command", "--run"];

/// Interpreters run on a script: the script's name stands in for the program.
const SCRIPT_INTERPRETERS: [&str; 4] = ["node", "nodejs", "bun", "deno"];
const INTERPRETER_VALUE_FLAGS: [&str; 13] = [
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
    "-e",
    "--eval",
    "-p",
    "--print",
    "--cwd",
    "--env-file",
    "--conditions",
    "-C",
];
const ENV_VALUE_FLAGS: [&str; 6] = ["-u", "--unset", "-C", "--chdir", "-S", "--split-string"];
const RUNNER_VALUE_FLAGS: [&str; 2] = ["-p", "--package"];

const MAX_UNWRAP_DEPTH: usize = 8;

static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z_]\w*=", ""));
static SHELL_C_FLAG: LazyLock<Regex> = LazyLock::new(|| re(r"^-[a-z]*c[a-z]*$", ""));
static SCRIPT_PATH: LazyLock<Regex> = LazyLock::new(|| re(r"[\\/]|\.[cm]?[jt]s$", ""));
static SCRIPT_EXT: LazyLock<Regex> = LazyLock::new(|| re(r"\.[cm]?[jt]s$", ""));
static SUBSTITUTIONS: LazyLock<Regex> = LazyLock::new(|| re(r"\$\(|[<>]\(|`|\)", "g"));
static REDIRECTS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:\{\w+\}|\d*)(?:>>?|<<<|<<-?|<)&?[ \t]*[^ \t\n;&|()]+",
        "g",
    )
});
static OPERATORS: LazyLock<Regex> = LazyLock::new(|| re(r"&&|\|\||;|&|\||\n", "g"));
static EDGE_QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r#"^['"]|['"]$"#, "g"));

/// For programs that run the rest of their words as a command: the flags that take a value and how many positionals
/// come
/// first.
fn prefix(program: &str) -> Option<(&'static [&'static str], usize)> {
    match program {
        "time" | "command" | "nohup" | "setsid" | "corepack" | "cross-env" => Some((&[], 0)),
        "exec" => Some((&["-a"], 0)),
        "nice" => Some((&["-n"], 0)),
        "timeout" => Some((&["-s", "-k", "--signal", "--kill-after"], 1)),
        "xargs" => Some((&["-I", "-n", "-P", "-L", "-d", "-E", "-s"], 0)),
        "ionice" => Some((&["-c", "-n", "-p", "-P", "-u"], 0)),
        "stdbuf" => Some((&["-i", "-o", "-e"], 0)),
        "sudo" => Some((&["-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T"], 0)),
        "dotenv" => Some((&["-e", "-c", "-p", "-v"], 0)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Invocation {
    /// `VAR=value` words before the program.
    pub env: Vec<String>,
    pub program: String,
    pub args: Vec<String>,
    pub is_package_script: bool,
    /// The package manager a package script ran through (`pnpm` in `pnpm build`).
    pub manager: Option<String>,
    /// The manager's own flags before the script (`--filter web`, `-C dir`) pick where it runs.
    pub manager_flags: Vec<String>,
}

pub(crate) fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn is_assignment(word: &str) -> bool {
    is_match(&ASSIGNMENT, word)
}

fn has(set: &[&str], word: &str) -> bool {
    set.contains(&word)
}

fn span(words: &[String], from: usize, to: usize) -> Vec<String> {
    words
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .cloned()
        .collect()
}

fn tail(words: &[String], from: usize) -> Vec<String> {
    words.iter().skip(from).cloned().collect()
}

fn joined(first: &[String], then: &[String]) -> Vec<String> {
    first.iter().chain(then).cloned().collect()
}

/// One word list per simple command.
///
/// A line that does not parse is also cut at every operator, so nothing in it hides.
fn segments_of(cmd: &str) -> Vec<Vec<String>> {
    let mut script = ast::parse(cmd);

    // The guard must over-detect, so both readings of a continued line are kept.
    if cmd.contains("\\\n") {
        let joined = ast::parse(&cmd.replace("\\\n", ""));

        script.unparsed |= joined.unparsed;

        for words in joined.commands {
            if !script.commands.contains(&words) {
                script.commands.push(words);
            }
        }
    }

    if !script.unparsed && !script.odd_redirect {
        return script.commands;
    }

    let spaced = replace_with(&SUBSTITUTIONS, cmd, true, |_| " ; ".to_owned());
    let flattened = replace_with(&REDIRECTS, &spaced, true, |_| " ".to_owned());
    let pieces =
        OPERATORS
            .find_iter(&flattened)
            .fold((Vec::new(), 0), |(mut pieces, last), found| {
                pieces.push(flattened.get(last..found.start()).unwrap_or_default());

                (pieces, found.end())
            });
    let (mut parts, last) = pieces;

    parts.push(flattened.get(last..).unwrap_or_default());

    let blanks = |ch: char| ch == ' ' || ch == '\t';
    let exact = parts
        .iter()
        .filter(|part| part.contains(|ch: char| is_ws(ch) && !blanks(ch)))
        .map(|part| {
            part.split(blanks)
                .map(|word| replace_with(&EDGE_QUOTE, word, true, |_| String::new()))
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
        });
    let cut = parts
        .iter()
        .map(|part| {
            trim(part)
                .split(is_ws)
                .map(|word| replace_with(&EDGE_QUOTE, word, true, |_| String::new()))
                .map(|word| word.trim_start_matches('\\').to_owned())
                .filter(|word| !word.is_empty())
                .skip_while(|word| word == "!")
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty());

    script
        .commands
        .into_iter()
        .chain(cut)
        .chain(exact)
        .collect()
}

/// Returns (assignments, rest).
fn strip_env(words: &[String]) -> (Vec<String>, Vec<String>) {
    let start = words.iter().position(|word| !is_assignment(word));
    let lead = start.map_or_else(|| words.to_vec(), |at| span(words, 0, at));
    let rest = start.map_or_else(Vec::new, |at| tail(words, at));

    if basename(rest.first().map_or("", String::as_str)) != "env" {
        return (lead, rest);
    }

    let at = first_positional(&rest, 1, &ENV_VALUE_FLAGS);
    let (inner_env, inner_rest) = strip_env(&tail(&rest, at));

    (joined(&lead, &inner_env), inner_rest)
}

/// The index of the first word at or after `from`, skipping flags and the values of `value_flags`; `words.len()` when
/// none.
fn first_positional(words: &[String], from: usize, value_flags: &[&str]) -> usize {
    words
        .iter()
        .enumerate()
        .skip(from)
        .find(|(index, word)| {
            let previous = if *index > from {
                words.get(index.saturating_sub(1))
            } else {
                None
            };

            !word.starts_with('-') && !previous.is_some_and(|prog| has(value_flags, prog))
        })
        .map_or(words.len(), |(index, _)| index)
}

/// The words a wrapper runs as its command; `None` when `program` is no such wrapper.
///
/// `overbridge shell` is unwrapped, never `overbridge check`, the sanctioned path.
fn wrapped_command(program: &str, rest: &[String]) -> Option<Vec<String>> {
    if !has(&COMMAND_FLAG_PROGRAMS, program) {
        return None;
    }

    let sub = rest.get(first_positional(rest, 1, &[])).map(String::as_str);

    if matches!(program, "overbridge" | "ob")
        && !matches!(sub, Some("shell" | "agent-exec" | "fails-on-base"))
    {
        return None;
    }

    if program == "direnv" {
        if sub != Some("exec") {
            return None;
        }

        let exec = rest.iter().position(|word| word == "exec").unwrap_or(0);

        return Some(tail(
            rest,
            first_positional(rest, exec.saturating_add(1), &[]).saturating_add(1),
        ));
    }

    let flag = rest
        .iter()
        .enumerate()
        // the words after `--` are the inner command's own
        .take_while(|(_, word)| *word != "--")
        .find(|(index, word)| *index > 0 && has(&COMMAND_FLAGS, word))
        .map(|(index, _)| index);

    if let Some(flag) = flag {
        // the value is a command line (`--run "nx build"`) or, for nix develop, the program's own words
        return Some(match rest.get(flag.saturating_add(1)) {
            None => Vec::new(),
            Some(value) if program == "nix-shell" || value.chars().any(is_ws) => {
                vec!["sh".to_owned(), "-c".to_owned(), value.clone()]
            }
            Some(_) => tail(rest, flag.saturating_add(1)),
        });
    }

    rest.iter()
        .position(|word| word == "--")
        .map(|dash| tail(rest, dash.saturating_add(1)))
}

/// `node ./node_modules/.bin/ng build` gives the script name without directory or `.js`, and the words after it.
fn interpreted_script(program: &str, rest: &[String]) -> Option<(String, Vec<String>)> {
    if !has(&SCRIPT_INTERPRETERS, program) {
        return None;
    }

    let at = first_positional(
        rest,
        if program == "deno" { 2 } else { 1 },
        &INTERPRETER_VALUE_FLAGS,
    );
    let script = rest.get(at)?;

    // `bun test`, `bun x` and `bun run` are the package manager's, not a script
    if !is_match(&SCRIPT_PATH, script) {
        return None;
    }

    Some((
        replace_with(&SCRIPT_EXT, basename(script), true, |_| String::new()),
        tail(rest, at.saturating_add(1)),
    ))
}

fn shell_script(rest: &[String]) -> Option<&str> {
    let flag = rest
        .iter()
        .enumerate()
        .find(|(index, word)| *index > 0 && is_match(&SHELL_C_FLAG, word))
        .map(|(index, _)| index)?;

    rest.get(flag.saturating_add(1)).map(String::as_str)
}

/// Every command a shell command line runs, quote-aware and unwrapped as [`invocations`] does.
#[must_use]
pub fn command_invocations(cmd: &str, vocabulary: Vocabulary) -> Vec<Invocation> {
    segments_of(cmd)
        .iter()
        .flat_map(|words| invocations(words, 0, vocabulary))
        .collect()
}

/// The package runner (`npx`, `pnpm dlx`, `bun x`, `npm exec` ...) the line runs; `None` when none.
///
/// Only a runner in command position counts, unwrapped like [`invocations`]; quoted text never matches.
#[must_use]
pub fn runner_in(cmd: &str, vocabulary: Vocabulary) -> Option<String> {
    segments_of(cmd)
        .iter()
        .find_map(|words| runner_of(words, 0, vocabulary))
}

fn runner_of(argv: &[String], depth: usize, vocabulary: Vocabulary) -> Option<String> {
    let (_, rest) = strip_env(argv);
    let program = basename(rest.first().map_or("", String::as_str));

    if program.is_empty() || depth > MAX_UNWRAP_DEPTH {
        return None;
    }

    if has(&SHELLS, program) {
        return segments_of(shell_script(&rest)?)
            .iter()
            .find_map(|words| runner_of(words, depth.saturating_add(1), vocabulary));
    }

    if let Some(inner) = wrapped_command(program, &rest) {
        return runner_of(&inner, depth.saturating_add(1), vocabulary);
    }

    if let Some((flags, positionals)) = prefix(program) {
        return runner_of(
            &tail(
                &rest,
                first_positional(&rest, 1, flags).saturating_add(positionals),
            ),
            depth.saturating_add(1),
            vocabulary,
        );
    }

    if vocabulary.is_runner(program) {
        return Some(program.to_owned());
    }

    let manager = vocabulary.package_manager(program)?;

    let sub = rest
        .get(first_positional(&rest, 1, &PM_VALUE_FLAGS))
        .map(String::as_str);

    sub.filter(|sub| has(manager.runner_subcommands, sub))
        .map(|sub| format!("{program} {sub}"))
}

#[must_use]
pub fn invocations(argv: &[String], depth: usize, vocabulary: Vocabulary) -> Vec<Invocation> {
    let (env, rest) = strip_env(argv);
    let program = basename(rest.first().map_or("", String::as_str));
    let unwrap =
        |words: &[String]| invocations(&joined(&env, words), depth.saturating_add(1), vocabulary);

    if program.is_empty() || depth > MAX_UNWRAP_DEPTH {
        return Vec::new();
    }

    if has(&SHELLS, program) {
        return shell_script(&rest).map_or_else(Vec::new, |script| {
            segments_of(script)
                .iter()
                .flat_map(|word| unwrap(word))
                .collect()
        });
    }

    if let Some(inner) = wrapped_command(program, &rest) {
        return unwrap(&inner);
    }

    if let Some((flags, positionals)) = prefix(program) {
        return unwrap(&tail(
            &rest,
            first_positional(&rest, 1, flags).saturating_add(positionals),
        ));
    }

    if let Some((script, args)) = interpreted_script(program, &rest) {
        return vec![Invocation {
            env,
            program: script,
            args,
            ..Invocation::default()
        }];
    }

    if vocabulary.is_runner(program) {
        return unwrap(&tail(
            &rest,
            first_positional(&rest, 1, &RUNNER_VALUE_FLAGS),
        ));
    }

    if let Some(manager) = vocabulary.package_manager(program) {
        return package_manager_calls(manager, &env, &rest, &unwrap, vocabulary);
    }

    vec![Invocation {
        env,
        program: program.to_owned(),
        args: tail(&rest, 1),
        ..Invocation::default()
    }]
}

fn package_manager_calls(
    manager: &PackageManager,
    env: &[String],
    rest: &[String],
    unwrap: &dyn Fn(&[String]) -> Vec<Invocation>,
    vocabulary: Vocabulary,
) -> Vec<Invocation> {
    let program = manager.name;
    let at = first_positional(rest, 1, &PM_VALUE_FLAGS);
    let Some(sub) = rest.get(at).map(String::as_str) else {
        return Vec::new();
    };

    if has(&EXEC_SUBCOMMANDS, sub) {
        return unwrap(&tail(
            rest,
            first_positional(rest, at.saturating_add(1), &PM_VALUE_FLAGS),
        ));
    }

    // `workspace <name> <script>` runs the script in one package
    if manager.has_workspace_subcommand && sub == "workspace" {
        return unwrap(&joined(
            &[program.to_owned()],
            &tail(rest, at.saturating_add(2)),
        ));
    }

    if sub == "run" || sub == "run-script" {
        let name_at = first_positional(rest, at.saturating_add(1), &PM_VALUE_FLAGS);

        return rest.get(name_at).map_or_else(Vec::new, |name| {
            vec![package_call(
                env,
                name,
                tail(rest, name_at.saturating_add(1)),
                (
                    program,
                    joined(
                        &span(rest, 1, at),
                        &span(rest, at.saturating_add(1), name_at),
                    ),
                ),
                vocabulary,
            )]
        });
    }

    // the manager's own runner, not a script
    if manager.has_own_test_runner && sub == "test" {
        return vec![Invocation {
            env: env.to_vec(),
            program: format!("{program} test"),
            args: tail(rest, at.saturating_add(1)),
            ..Invocation::default()
        }];
    }

    vec![package_call(
        env,
        sub,
        tail(rest, at.saturating_add(1)),
        (program, span(rest, 1, at)),
        vocabulary,
    )]
}

/// A provider's package binary runs by name; any other name is a package script.
fn package_call(
    env: &[String],
    name: &str,
    args: Vec<String>,
    (manager, manager_flags): (&str, Vec<String>),
    vocabulary: Vocabulary,
) -> Invocation {
    let is_package_script = !vocabulary.is_package_binary(name);

    Invocation {
        env: env.to_vec(),
        program: name.to_owned(),
        args,
        is_package_script,
        manager: is_package_script.then(|| manager.to_owned()),
        manager_flags: if is_package_script {
            manager_flags
        } else {
            Vec::new()
        },
    }
}
