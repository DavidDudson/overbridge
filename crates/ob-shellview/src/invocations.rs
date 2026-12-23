//! The commands a shell command line runs, unwrapped from shells, env prefixes, package runners and wrappers such as
//! `timeout`. Splits a command into its invocations.

use std::sync::LazyLock;

use regress::Regex;

use crate::js::{is_match, is_ws, re, replace_with, trim};
use crate::split::split_command;

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];
const RUNNERS: [&str; 3] = ["npx", "pnpx", "bunx"];
const PACKAGE_MANAGERS: [&str; 4] = ["pnpm", "npm", "yarn", "bun"];
const EXEC_SUBCOMMANDS: [&str; 3] = ["exec", "dlx", "x"];
const TEST_RUNNERS: [&str; 2] = ["vitest", "jest"];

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

/// Programs whose `-c`/`--command`/`--run` value (or the words after `--`) is a command line.
const COMMAND_FLAG_PROGRAMS: [&str; 12] = [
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
const COMMAND_FLAGS: [&str; 3] = ["-c", "--command", "--run"];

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
static REDIRECTS: LazyLock<Regex> = LazyLock::new(|| re(r"\d*(?:>>?|<)&?\s*[^\s;&|()]+", "g"));
static OPERATORS: LazyLock<Regex> = LazyLock::new(|| re(r"&&|\|\||;|\||\n", "g"));
static EDGE_QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r#"^['"]|['"]$"#, "g"));

/// Programs that run the rest of their words as a command: the flags that take a value, and how many positionals come first.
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

/// One command a line runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Invocation {
    /// `VAR=value` words before the program.
    pub env: Vec<String>,
    pub program: String,
    pub args: Vec<String>,
    /// A package script (`pnpm test`) rather than a binary.
    pub is_package_script: bool,
    /// The package manager a package script ran through (`pnpm` in `pnpm build`).
    pub manager: Option<String>,
    /// The manager's own flags before the script (`--filter web`, `-C dir`), which pick where it runs.
    pub manager_flags: Vec<String>,
}

fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn is_assignment(word: &str) -> bool {
    is_match(&ASSIGNMENT, word)
}

fn has(set: &[&str], word: &str) -> bool {
    set.contains(&word)
}

/// `words.slice(from, to)`.
fn span(words: &[String], from: usize, to: usize) -> Vec<String> {
    words
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .cloned()
        .collect()
}

/// `words.slice(from)`.
fn tail(words: &[String], from: usize) -> Vec<String> {
    words.iter().skip(from).cloned().collect()
}

fn joined(first: &[String], then: &[String]) -> Vec<String> {
    first.iter().chain(then).cloned().collect()
}

/// `text.split(re)` for a global `re`.
fn split_on(re: &Regex, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut last = 0;

    for found in re.find_iter(text) {
        out.push(text.get(last..found.start()).unwrap_or_default().to_owned());
        last = found.end();
    }

    out.push(text.get(last..).unwrap_or_default().to_owned());
    out
}

/// The words of `cmd`, one list per simple command. A command the splitter refuses (substitutions, redirects) is retried with
/// the redirects dropped and each substitution split out as its own command, and split on spaces as a last resort.
fn segments_of(cmd: &str) -> Vec<Vec<String>> {
    if let Ok(segments) = split_command(cmd) {
        return segments;
    }

    let spaced = replace_with(&SUBSTITUTIONS, cmd, true, |_| " ; ".to_owned());
    let flattened = replace_with(&REDIRECTS, &spaced, true, |_| " ".to_owned());

    if let Ok(segments) = split_command(&flattened) {
        return segments;
    }

    split_on(&OPERATORS, &flattened)
        .iter()
        .map(|part| {
            trim(part)
                .split(is_ws)
                .filter(|word| !word.is_empty())
                .map(|word| replace_with(&EDGE_QUOTE, word, true, |_| String::new()))
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// `words` without its leading `VAR=value` assignments and `env` wrapper: (the assignments, the rest).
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

/// The index of the first word at or after `from` that is not a flag or the value of one of `value_flags`; `words.len()` when none.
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

/// The words a wrapper runs as its command, or `None` when `program` is no such wrapper: `direnv exec <dir> cmd`, `overbridge shell [repo] -- cmd`
/// (never `overbridge check`, the sanctioned path), `nix develop -c cmd`, `nix-shell --run "cmd"`, `devenv shell -- cmd`, `mise exec -- cmd`.
fn wrapped_command(program: &str, rest: &[String]) -> Option<Vec<String>> {
    if !has(&COMMAND_FLAG_PROGRAMS, program) {
        return None;
    }

    let sub = rest.get(first_positional(rest, 1, &[])).map(String::as_str);

    if matches!(program, "overbridge" | "ob") && !matches!(sub, Some("shell" | "agent-exec")) {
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
        // what follows `--` is the inner command's own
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

/// `node ./node_modules/.bin/ng build`: the script's name (no directory, no `.js`) and the words after it.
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

/// The inner shell script of `sh -c '...'`, when `rest` is a shell run that way.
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
pub fn command_invocations(cmd: &str) -> Vec<Invocation> {
    segments_of(cmd)
        .iter()
        .flat_map(|words| invocations(words, 0))
        .collect()
}

/// The package runner (`npx`, `pnpm dlx`, `bun x`, `npm exec` ...) a shell command line runs in command position, unwrapped like
/// [`invocations`]; `None` when it runs none. Quoted text never matches.
#[must_use]
pub fn runner_in(cmd: &str) -> Option<String> {
    segments_of(cmd)
        .iter()
        .find_map(|words| runner_of(words, 0))
}

fn runner_of(argv: &[String], depth: usize) -> Option<String> {
    let (_, rest) = strip_env(argv);
    let program = basename(rest.first().map_or("", String::as_str));

    if program.is_empty() || depth > MAX_UNWRAP_DEPTH {
        return None;
    }

    if has(&SHELLS, program) {
        return segments_of(shell_script(&rest)?)
            .iter()
            .find_map(|words| runner_of(words, depth.saturating_add(1)));
    }

    if let Some(inner) = wrapped_command(program, &rest) {
        return runner_of(&inner, depth.saturating_add(1));
    }

    if let Some((flags, positionals)) = prefix(program) {
        return runner_of(
            &tail(
                &rest,
                first_positional(&rest, 1, flags).saturating_add(positionals),
            ),
            depth.saturating_add(1),
        );
    }

    if has(&RUNNERS, program) {
        return Some(program.to_owned());
    }

    if !has(&PACKAGE_MANAGERS, program) {
        return None;
    }

    let sub = rest
        .get(first_positional(&rest, 1, &PM_VALUE_FLAGS))
        .map(String::as_str);

    match (program, sub) {
        ("bun", Some("x")) | ("npm", Some("exec")) => sub.map(|at| format!("{program} {at}")),
        (prog, Some("dlx")) if prog != "bun" => Some(format!("{prog} dlx")),
        _ => None,
    }
}

/// Every command `argv` runs, unwrapped from shells, env prefixes, runners, package managers and prefixes such as `timeout`.
#[must_use]
pub fn invocations(argv: &[String], depth: usize) -> Vec<Invocation> {
    let (env, rest) = strip_env(argv);
    let program = basename(rest.first().map_or("", String::as_str));
    let unwrap = |words: &[String]| invocations(&joined(&env, words), depth.saturating_add(1));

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

    if has(&RUNNERS, program) {
        return unwrap(&tail(
            &rest,
            first_positional(&rest, 1, &RUNNER_VALUE_FLAGS),
        ));
    }

    if has(&PACKAGE_MANAGERS, program) {
        return package_manager_calls(program, &env, &rest, &unwrap);
    }

    vec![Invocation {
        env,
        program: program.to_owned(),
        args: tail(&rest, 1),
        ..Invocation::default()
    }]
}

fn package_manager_calls(
    program: &str,
    env: &[String],
    rest: &[String],
    unwrap: &dyn Fn(&[String]) -> Vec<Invocation>,
) -> Vec<Invocation> {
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

    // `yarn workspace <name> <script>` runs the script in one package
    if program == "yarn" && sub == "workspace" {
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
                program,
                joined(
                    &span(rest, 1, at),
                    &span(rest, at.saturating_add(1), name_at),
                ),
            )]
        });
    }

    // `bun test` is bun's own runner, not a script
    if program == "bun" && sub == "test" {
        return vec![Invocation {
            env: env.to_vec(),
            program: "bun test".to_owned(),
            args: tail(rest, at.saturating_add(1)),
            ..Invocation::default()
        }];
    }

    vec![package_call(
        env,
        sub,
        tail(rest, at.saturating_add(1)),
        program,
        span(rest, 1, at),
    )]
}

/// `pnpm nx …` runs the nx binary and `pnpm vitest …` the runner; any other name is a package script.
fn package_call(
    env: &[String],
    name: &str,
    args: Vec<String>,
    manager: &str,
    manager_flags: Vec<String>,
) -> Invocation {
    let is_package_script = name != "nx" && !has(&TEST_RUNNERS, name);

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

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn runs(cmd: &str) -> Vec<(String, Vec<String>)> {
        command_invocations(cmd)
            .into_iter()
            .map(|index| (index.program, index.args))
            .collect()
    }

    fn call(program: &str, args: &[&str]) -> (String, Vec<String>) {
        (
            program.to_owned(),
            args.iter().map(|arg| (*arg).to_owned()).collect(),
        )
    }

    #[rstest]
    #[case::plain("git status", &[("git", &["status"][..])])]
    #[case::env_prefix("CI=1 FOO=a env -u X nx test", &[("nx", &["test"][..])])]
    #[case::chain("a 1 && b 2 | c", &[("a", &["1"][..]), ("b", &["2"][..]), ("c", &[][..])])]
    #[case::timeout("timeout 5 nx build", &[("nx", &["build"][..])])]
    #[case::shell_c("bash -lc 'nx build && echo hi'", &[("nx", &["build"][..]), ("echo", &["hi"][..])])]
    #[case::runner("npx -p x nx build", &[("nx", &["build"][..])])]
    #[case::direnv("direnv exec . nx test", &[("nx", &["test"][..])])]
    #[case::nix_run("nix develop -c nx test", &[("nx", &["test"][..])])]
    #[case::nix_shell("nix-shell --run 'nx test'", &[("nx", &["test"][..])])]
    #[case::dash_dash("overbridge shell app -- nx test", &[("nx", &["test"][..])])]
    #[case::agent_exec("overbridge agent-exec w -- nx test", &[("nx", &["test"][..])])]
    #[case::inner_flag("ob agent-exec w -- git -c a=b switch main", &[("git", &["-c", "a=b", "switch", "main"][..])])]
    #[case::check_is_sanctioned("overbridge check app -- nx test", &[("overbridge", &["check", "app", "--", "nx", "test"][..])])]
    #[case::node_script("node node_modules/.bin/ng.js build", &[("ng", &["build"][..])])]
    #[case::pnpm_exec("pnpm exec vitest run", &[("vitest", &["run"][..])])]
    #[case::bun_test("bun test a.ts", &[("bun test", &["a.ts"][..])])]
    #[case::substitution("echo $(nx test)", &[("echo", &[][..]), ("nx", &["test"][..])])]
    fn unwraps(#[case] cmd: &str, #[case] want: &[(&str, &[&str])]) {
        let want: Vec<_> = want.iter().map(|(prog, arg)| call(prog, arg)).collect();

        assert_eq!(runs(cmd), want);
    }

    #[test]
    fn a_package_script_keeps_its_manager_and_flags() {
        let got = command_invocations("pnpm --filter web build --x");

        assert_eq!(
            got,
            vec![Invocation {
                env: vec![],
                program: "build".into(),
                args: vec!["--x".into()],
                is_package_script: true,
                manager: Some("pnpm".into()),
                manager_flags: vec!["--filter".into(), "web".into()],
            }]
        );
        assert_eq!(
            command_invocations("pnpm nx build")[0].is_package_script,
            false
        );
    }

    #[rstest]
    #[case("npx foo", Some("npx"))]
    #[case("pnpm dlx foo", Some("pnpm dlx"))]
    #[case("bun x foo", Some("bun x"))]
    #[case("npm exec foo", Some("npm exec"))]
    #[case("sudo bunx foo", Some("bunx"))]
    #[case("sh -c 'npx foo'", Some("npx"))]
    #[case("bun dlx foo", None)]
    #[case("echo 'npx foo'", None)]
    #[case("pnpm build", None)]
    fn runners(#[case] cmd: &str, #[case] want: Option<&str>) {
        assert_eq!(runner_in(cmd).as_deref(), want);
    }
}
