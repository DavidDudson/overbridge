//! Sleeps used as a wait, in a shell command or a REPL script, and commands that only watch.
//!
//! A `while` or `until` loop with a sleep waits for a condition, and so does a counted loop that can
//! sleep [`LONG_WAIT_SECONDS`] or more. A loop over items only paces its work.

use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::{Language, Node, Parser};

use crate::ast::{children, text, tree_of, unquote};
use crate::invocations::{COMMAND_FLAG_PROGRAMS, COMMAND_FLAGS, Invocation, basename, invocations};
use crate::vocab::Vocabulary;

/// The longest a counted loop or one sleep may hold a call.
pub const LONG_WAIT_SECONDS: f64 = 30.0;

/// The wait a REPL script makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptWait {
    Loop,
    Long,
}

/// Whether `cmd`, or a `bash -c` script in it, sleeps in a loop that waits.
#[must_use]
pub fn shell_waits_in_loop(cmd: &str) -> bool {
    shell_loops(cmd, 0)
}

/// The wait in the JavaScript of a REPL script. A long single sleep wins over a loop.
#[must_use]
pub fn script_wait(code: &str) -> Option<ScriptWait> {
    let tree = parse_as(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), code)?;
    let nodes = descendants(tree.root_node());

    let long = nodes
        .iter()
        .filter_map(|node| script_sleep(*node, code))
        .any(|seconds| seconds >= LONG_WAIT_SECONDS);
    if long {
        return Some(ScriptWait::Long);
    }

    nodes
        .iter()
        .any(|node| script_loop_waits(*node, code))
        .then_some(ScriptWait::Loop)
}

/// The longest a command that only watches may hold a call before the user is asked.
pub const MAX_WATCH_SECONDS: f64 = 60.0;

/// The programs [`follows`] knows.
const FOLLOWERS: [&str; 12] = [
    "watch",
    "tail",
    "less",
    "journalctl",
    "dmesg",
    "kubectl",
    "oc",
    "docker",
    "podman",
    "docker-compose",
    "podman-compose",
    "inotifywait",
];

const SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "ksh"];

/// Global options of `docker` and `kubectl` that take the next word.
const DOCKER_VALUE_FLAGS: [&str; 10] = [
    "-H",
    "--host",
    "--context",
    "-c",
    "-l",
    "--log-level",
    "--config",
    "--tlscacert",
    "--tlscert",
    "--tlskey",
];
const COMPOSE_VALUE_FLAGS: [&str; 7] = [
    "-f",
    "--file",
    "-p",
    "--project-name",
    "--profile",
    "--env-file",
    "--project-directory",
];
const KUBE_VALUE_FLAGS: [&str; 23] = [
    "-n",
    "--namespace",
    "--context",
    "--cluster",
    "--kubeconfig",
    "--user",
    "-s",
    "--server",
    "--token",
    "--as",
    "--as-group",
    "--as-uid",
    "--request-timeout",
    "--certificate-authority",
    "--client-certificate",
    "--client-key",
    "--tls-server-name",
    "--cache-dir",
    "--username",
    "--password",
    "-v",
    "--v",
    "--vmodule",
];

/// Whether `cmd`, or a `bash -c` script in it, follows something that need never end (`tail -f`, `watch`), with no `timeout` of
/// [`MAX_WATCH_SECONDS`] or less around it.
#[must_use]
pub fn shell_only_watches(cmd: &str, vocabulary: Vocabulary) -> bool {
    shell_watches(cmd, 0, vocabulary)
}

fn shell_watches(cmd: &str, depth: usize, vocabulary: Vocabulary) -> bool {
    let Some(tree) = tree_of(cmd) else {
        return false;
    };

    let (commands, redirected) = foreground(tree.root_node(), cmd);

    commands.into_iter().any(|node| {
        let words: Vec<String> = children(node)
            .into_iter()
            .map(|child| unquote(text(child, cmd)))
            .collect();

        let reads_file = redirected.contains(&node.id());
        let calls = invocations(&words, 0, vocabulary);
        // a shell named in text that is only printed runs nothing
        let prints = calls.iter().any(|call| {
            matches!(call.program.as_str(), "echo" | "printf") && written(&call.program, &words)
        });

        !timeout_bounds(&words)
            && !only_looks_up(&words)
            && (calls
                .iter()
                .any(|call| follows(call, reads_file) && written(&call.program, &words))
                || !prints
                    && depth < MAX_SCRIPT_DEPTH
                    && inner_script(node, cmd)
                        .or_else(|| wrapper_script(&words))
                        .is_some_and(|script| {
                            shell_watches(script, depth.saturating_add(1), vocabulary)
                        }))
    })
}

/// The commands the call waits for, and those among them that read a file on stdin. A statement ended by `&` runs beside the
/// call, and a function body runs only where the function is called.
fn foreground<'t>(root: Node<'t>, source: &str) -> (Vec<Node<'t>>, BTreeSet<usize>) {
    let mut functions: BTreeMap<&str, Node<'t>> = descendants(root)
        .into_iter()
        .filter(|node| node.kind() == "function_definition")
        .filter_map(|node| {
            let name = node.child_by_field_name("name")?;
            Some((text(name, source), node.child_by_field_name("body")?))
        })
        .collect();
    let mut redirected = BTreeSet::new();
    let mut found = vec![root];
    let mut at = 0;
    while let Some(node) = found.get(at).copied() {
        at = at.saturating_add(1);

        match node.kind() {
            "function_definition" => continue,
            "redirected_statement" => redirected.extend(redirected_command(node, source)),
            "command" => found.extend(
                node.child_by_field_name("name")
                    .and_then(|name| functions.remove(text(name, source))),
            ),
            _ => {}
        }

        let below = children(node);
        let next = below.iter().skip(1).map(Some).chain([None]);

        found.extend(
            below
                .iter()
                .zip(next)
                .filter(|(_, after)| after.is_none_or(|sign| sign.kind() != "&"))
                .map(|(child, _)| *child),
        );
    }

    found.retain(|node| node.kind() == "command");
    (found, redirected)
}

/// The command a `< file` feeds. `< <(build)` is a pipe, and `< /dev/null` holds nothing to follow.
fn redirected_command(statement: Node<'_>, source: &str) -> Option<usize> {
    children(statement)
        .into_iter()
        .filter(|child| child.kind() == "file_redirect")
        .map(|child| text(child, source).trim_start_matches('0'))
        .filter_map(|redirect| redirect.strip_prefix('<'))
        .map(str::trim)
        .any(|file| {
            !file.starts_with(['(', '&', '>']) && !file.starts_with("<(") && file != "/dev/null"
        })
        .then(|| statement.child_by_field_name("body"))?
        .map(|body| body.id())
}

/// `command -v watch` runs nothing that follows.
fn only_looks_up(words: &[String]) -> bool {
    let first = words.first().map(String::as_str);
    let flag = words.get(1).map(String::as_str);

    first == Some("command") && matches!(flag, Some("-v" | "-V"))
}

/// `--help` taken by the follower itself: after `watch`'s command it belongs to that command.
fn asks_help(program: &str, args: &[&str]) -> bool {
    let mut rest = args.iter().take_while(|arg| **arg != "--");

    while let Some(arg) = rest.next() {
        if *arg == "--help" {
            return true;
        }
        if program == "watch" {
            if matches!(*arg, "-n" | "--interval" | "-q" | "--equexit") {
                rest.next();
            } else if !arg.starts_with('-') {
                return false;
            }
        }
    }
    false
}

/// The command line a dev-shell wrapper takes as one word (`nix develop -c '...'`).
fn wrapper_script(words: &[String]) -> Option<&str> {
    words
        .iter()
        .any(|word| COMMAND_FLAG_PROGRAMS.contains(&basename(word)))
        .then_some(())?;

    words
        .iter()
        .skip_while(|word| !COMMAND_FLAGS.contains(&word.as_str()))
        .nth(1)
        .filter(|script| script.contains(char::is_whitespace))
        .map(String::as_str)
}

/// A `timeout` wrapper short enough to end the watch. A duration of 0 sets no limit.
fn timeout_bounds(words: &[String]) -> bool {
    // a `timeout` taken as an argument, by the follower (`watch timeout 3 x`) or by a shell's script, does not end the call
    let mut rest = words
        .iter()
        .take_while(|word| {
            !FOLLOWERS.contains(&basename(word)) && !SHELLS.contains(&basename(word))
        })
        .skip_while(|word| basename(word) != "timeout")
        .skip(1);

    while let Some(word) = rest.next() {
        if matches!(word.as_str(), "-s" | "-k" | "--signal" | "--kill-after") {
            rest.next();
        } else if !word.starts_with('-') {
            return seconds(word).is_some_and(|limit| limit > 0.0 && limit <= MAX_WATCH_SECONDS);
        }
    }
    false
}

/// Whether `program` is a word of the command, not one read from a quoted script, which has its own check. A script an
/// interpreter runs (`node watch.js`) is not the `watch` program.
fn written(program: &str, words: &[String]) -> bool {
    words.iter().any(|word| basename(word) == program)
}

fn follows(call: &Invocation, reads_file: bool) -> bool {
    if call.is_package_script {
        return false;
    }

    let args: Vec<&str> = call.args.iter().map(String::as_str).collect();

    if asks_help(&call.program, &args) {
        return false;
    }

    match call.program.as_str() {
        "watch" => true,
        "tail" => follow_flag(&args, "fF", "ncs") && (reads_file || names_a_file(&args)),
        "less" => args.contains(&"+F"),
        "journalctl" => follow_flag(&args, "f", "cunpogStUbDM"),
        "dmesg" => follow_flag(&args, "wW", "fln") || args.contains(&"--follow-new"),
        "kubectl" | "oc" => follows_cluster(subcommand(&args, &KUBE_VALUE_FLAGS)),
        "docker" | "podman" => {
            let rest = subcommand(&args, &DOCKER_VALUE_FLAGS);

            follows_logs(match rest.split_first() {
                Some((&("compose" | "container" | "service"), below)) => {
                    subcommand(below, &COMPOSE_VALUE_FLAGS)
                }
                _ => rest,
            })
        }
        "docker-compose" | "podman-compose" => {
            follows_logs(subcommand(&args, &COMPOSE_VALUE_FLAGS))
        }
        "inotifywait" => !exits_within_limit(&args),
        _ => false,
    }
}

/// The words from the subcommand on, past the global options and their values.
fn subcommand<'a, 'b>(args: &'a [&'b str], value_flags: &[&str]) -> &'a [&'b str] {
    match args.split_first() {
        Some((flag, rest)) if flag.starts_with('-') => {
            let taken = usize::from(value_flags.contains(flag));

            subcommand(rest.get(taken..).unwrap_or_default(), value_flags)
        }
        _ => args,
    }
}

fn follows_logs(rest: &[&str]) -> bool {
    rest.first() == Some(&"logs") && follow_flag(rest, "f", "n")
}

fn follows_cluster(rest: &[&str]) -> bool {
    match rest.first() {
        Some(&"logs") => follow_flag(rest, "f", "cln"),
        Some(&"get") => {
            follow_flag(rest, "w", "lnof")
                || rest.iter().any(|arg| {
                    let (name, value) = arg.split_once('=').unwrap_or((arg, "true"));
                    matches!(name, "--watch" | "--watch-only") && value != "false"
                })
        }
        _ => false,
    }
}

/// `--follow`, or one of `letters` in a short flag cluster before a letter that takes the rest of the word as its value.
fn follow_flag(args: &[&str], letters: &str, value_letters: &str) -> bool {
    args.iter().take_while(|arg| **arg != "--").any(|arg| {
        if let Some(long) = arg.strip_prefix("--") {
            return long.split('=').next() == Some("follow") && !long.ends_with("=false");
        }

        arg.strip_prefix('-').is_some_and(|cluster| {
            !cluster.ends_with("=false")
                && cluster
                    .chars()
                    .take_while(|letter| !value_letters.contains(*letter))
                    .any(|letter| letters.contains(letter))
        })
    })
}

/// `tail -f` with no file reads its pipe, and ends with it.
fn names_a_file(args: &[&str]) -> bool {
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        if *arg == "--" {
            return rest.any(|operand| *operand != "-");
        }
        let takes_next = matches!(*arg, "--lines" | "--bytes" | "--sleep-interval" | "--pid")
            || arg.starts_with('-') && !arg.starts_with("--") && arg.ends_with(['n', 'c', 's']);

        if takes_next {
            rest.next();
        } else if !arg.starts_with('-') {
            return true;
        }
    }
    false
}

/// `inotifywait` waits for one event, without end unless `-t` says otherwise.
fn exits_within_limit(args: &[&str]) -> bool {
    let monitors = args.iter().any(|arg| {
        *arg == "--monitor" || arg.starts_with('-') && !arg.starts_with("--") && arg.contains('m')
    });
    let limit = args.iter().enumerate().find_map(|(at, arg)| {
        let next = || {
            args.get(at.saturating_add(1))
                .and_then(|next| seconds(next))
        };

        if *arg == "--timeout" {
            return next();
        }
        if let Some(long) = arg.strip_prefix("--") {
            return long.strip_prefix("timeout=").and_then(seconds);
        }
        // `-t 30`, `-t30` or `-qt 30`
        let (_, value) = arg.strip_prefix('-')?.split_once('t')?;
        if value.is_empty() {
            next()
        } else {
            seconds(value)
        }
    });

    !monitors && limit.is_some_and(|limit| limit > 0.0 && limit <= MAX_WATCH_SECONDS)
}

fn parse_as(language: &Language, source: &str) -> Option<tree_sitter::Tree> {
    let mut parser = Parser::new();
    parser.set_language(language).ok()?;
    parser.parse(source, None)
}

fn descendants(root: Node<'_>) -> Vec<Node<'_>> {
    let mut found = vec![root];
    let mut at = 0;
    while let Some(node) = found.get(at).copied() {
        found.extend(children(node));
        at = at.saturating_add(1);
    }
    found
}

/// A counted loop waits when all its rounds together reach the limit. An unknown sleep counts as a second.
fn too_long(rounds: u32, longest: f64) -> bool {
    f64::from(rounds) * longest >= LONG_WAIT_SECONDS
}

fn longest(sleeps: impl Iterator<Item = f64>) -> Option<f64> {
    sleeps.reduce(f64::max)
}

const MAX_SCRIPT_DEPTH: usize = 3;

fn shell_loops(cmd: &str, depth: usize) -> bool {
    let Some(tree) = tree_of(cmd) else {
        return false;
    };

    descendants(tree.root_node())
        .into_iter()
        .any(|node| match node.kind() {
            "while_statement" => {
                shell_longest(node, cmd).is_some_and(|seconds| while_waits(node, cmd, seconds))
            }
            "for_statement" | "c_style_for_statement" => shell_longest(node, cmd)
                .zip(shell_rounds(node, cmd))
                .is_some_and(|(seconds, rounds)| too_long(rounds, seconds)),
            "command" if depth < MAX_SCRIPT_DEPTH => inner_script(node, cmd)
                .is_some_and(|script| shell_loops(script, depth.saturating_add(1))),
            _ => false,
        })
}

/// The quoted script of `bash -c '...'`, wherever the shell sits in the command.
fn inner_script<'a>(node: Node<'_>, source: &'a str) -> Option<&'a str> {
    let words: Vec<&str> = children(node)
        .into_iter()
        .map(|child| text(child, source))
        .collect();
    let shell = words
        .iter()
        .position(|word| matches!(word.rsplit('/').next(), Some(name) if SHELLS.contains(&name)))?;
    let mut rest = words.iter().skip(shell.saturating_add(1));
    rest.find(|word| word.starts_with('-') && word.ends_with('c'))?;
    let quoted = *rest.next()?;

    ['\'', '"']
        .iter()
        .find_map(|quote| quoted.strip_prefix(*quote)?.strip_suffix(*quote))
}

/// `while read line` works through its input.
fn reads_input(node: Node<'_>, source: &str) -> bool {
    node.child_by_field_name("condition")
        .is_some_and(|condition| {
            descendants(condition).into_iter().any(|part| {
                part.child_by_field_name("name")
                    .is_some_and(|name| text(name, source) == "read")
            })
        })
}

/// A shell loop waits unless its condition bounds the rounds below the limit.
fn while_waits(node: Node<'_>, source: &str, longest: f64) -> bool {
    let condition = node
        .child_by_field_name("condition")
        .map_or("", |condition| text(condition, source));
    let bound = ["-lt ", "-le ", "<= ", "< ", "<=", "<"]
        .iter()
        .find_map(|operator| condition.split_once(operator))
        .and_then(|(left, right)| {
            // only a counter bounds the rounds: a command's output or elapsed time does not
            (!left.contains("SECONDS") && !left.contains("$(") && !left.contains('`'))
                .then(|| leading_number(right.trim_start()))?
        });

    !reads_input(node, source) && bound.is_none_or(|rounds| too_long(rounds, longest))
}

fn shell_longest(node: Node<'_>, source: &str) -> Option<f64> {
    longest(descendants(node).into_iter().filter_map(|inner| {
        let name = inner.child_by_field_name("name")?;
        let program = text(name, source).rsplit('/').next()?;
        (inner.kind() == "command" && program == "sleep").then(|| {
            let total: f64 = text(inner, source)
                .split_whitespace()
                .skip(1)
                .filter_map(|word| seconds(word.trim_matches(['\'', '"'])))
                .sum();
            if total > 0.0 { total } else { 1.0 }
        })
    }))
}

fn seconds(word: &str) -> Option<f64> {
    let (number, unit) = match word.char_indices().next_back()? {
        (at, 's') => (word.get(..at)?, 1.0),
        (at, 'm') => (word.get(..at)?, 60.0),
        (at, 'h') => (word.get(..at)?, 3600.0),
        (at, 'd') => (word.get(..at)?, 86400.0),
        _ => (word, 1.0),
    };
    number.parse::<f64>().ok().map(|value| value * unit)
}

/// The rounds of a `for` loop over numbers, else `None`: a loop over items only paces its work.
fn shell_rounds(node: Node<'_>, source: &str) -> Option<u32> {
    let whole = text(node, source);
    if node.kind() == "c_style_for_statement" {
        let header = whole.split_once("((")?.1.split_once("))")?.0;
        let mut parts = header.split(';');
        let (start, condition) = (parts.next()?, parts.next()?);
        return if condition.trim().is_empty() {
            Some(u32::MAX)
        } else {
            counted(start, condition)
        };
    }

    let list = whole
        .split_once(" in ")?
        .1
        .split(['\n', ';'])
        .next()?
        .trim();
    if let Some(range) = list
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        let mut parts = range.split("..");
        return rounds_between(parts.next()?, parts.next()?, parts.next());
    }
    let sequence = list
        .strip_prefix("$(seq ")
        .and_then(|rest| rest.strip_suffix(')'))
        .or_else(|| list.strip_prefix("`seq ")?.strip_suffix('`'));
    if let Some(args) = sequence {
        let words: Vec<&str> = args.split_whitespace().collect();
        return match words.as_slice() {
            [to] => to.parse().ok(),
            [from, to] => rounds_between(from, to, None),
            [from, step, to] => rounds_between(from, to, Some(step)),
            _ => None,
        };
    }

    list.split_whitespace()
        .all(|word| word.parse::<u32>().is_ok())
        .then(|| u32::try_from(list.split_whitespace().count()).ok())
        .flatten()
}

fn rounds_between(from: &str, to: &str, step: Option<&str>) -> Option<u32> {
    let (from, to): (u32, u32) = (from.parse().ok()?, to.parse().ok()?);
    let step = step.map_or(Some(1), |step| {
        step.trim_start_matches('-').parse::<u32>().ok()
    })?;
    from.abs_diff(to).checked_div(step)?.checked_add(1)
}

/// The rounds of a counter: up to the bound its condition names, or down from where it starts.
fn counted(start: &str, condition: &str) -> Option<u32> {
    if let Some((_, bound)) = condition.split_once('<') {
        return leading_number(bound.trim_start_matches('=').trim_start());
    }
    condition.split_once('>')?;
    leading_number(start.split_once('=')?.1.trim_start())
}

fn leading_number(expr: &str) -> Option<u32> {
    let digits: String = expr
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '_')
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The seconds of `sleep(ms)`, of `setTimeout(_, ms)` in a new promise, or of a `$` template that sleeps.
fn script_sleep(node: Node<'_>, source: &str) -> Option<f64> {
    if node.kind() != "call_expression" {
        return None;
    }
    let function = text(node.child_by_field_name("function")?, source);
    let arguments = node.child_by_field_name("arguments")?;

    if function == "$" && arguments.kind() == "template_string" {
        let command = text(arguments, source)
            .trim_matches('`')
            .strip_prefix("sleep ")?;
        return Some(seconds(command.split_whitespace().next()?).unwrap_or(1.0));
    }

    let mut cursor = arguments.walk();
    let args: Vec<Node<'_>> = arguments.named_children(&mut cursor).collect();
    let delay = match function {
        "sleep" => args.first(),
        "setTimeout" if resolves_a_promise(node, *args.first()?, source) => args.get(1),
        _ => return None,
    }?;

    Some(number(*delay, source).map_or(1.0, |ms| ms / 1000.0))
}

/// Whether `callback` only resolves the promise around `node`. A timer that rejects is a time limit.
fn resolves_a_promise(node: Node<'_>, callback: Node<'_>, source: &str) -> bool {
    let resolve = std::iter::successors(node.parent(), Node::parent)
        .find(|parent| {
            parent.kind() == "new_expression"
                && parent
                    .child_by_field_name("constructor")
                    .is_some_and(|made| text(made, source) == "Promise")
        })
        .and_then(|promise| promise.child_by_field_name("arguments")?.named_child(0))
        .and_then(|executor| {
            executor
                .child_by_field_name("parameter")
                .or_else(|| executor.child_by_field_name("parameters")?.named_child(0))
        })
        .map(|param| text(param, source));

    resolve.is_some_and(|resolve| {
        text(callback, source) == resolve
            || descendants(callback).into_iter().any(|part| {
                part.child_by_field_name("function")
                    .is_some_and(|called| text(called, source) == resolve)
            })
    })
}

/// A literal, or literals multiplied or added.
fn number(node: Node<'_>, source: &str) -> Option<f64> {
    match node.kind() {
        "number" => text(node, source).replace('_', "").parse().ok(),
        "binary_expression" => {
            let left = number(node.child_by_field_name("left")?, source)?;
            let right = number(node.child_by_field_name("right")?, source)?;
            match text(node.child_by_field_name("operator")?, source) {
                "*" => Some(left * right),
                "+" => Some(left + right),
                _ => None,
            }
        }
        _ => None,
    }
}

fn script_loop_waits(node: Node<'_>, source: &str) -> bool {
    let sleep = || {
        longest(
            descendants(node)
                .into_iter()
                .filter_map(|inner| script_sleep(inner, source)),
        )
    };

    let condition = || {
        node.child_by_field_name("condition")
            .filter(|condition| condition.kind() != "empty_statement")
            .map(|condition| text(condition, source))
    };

    match node.kind() {
        "while_statement" | "do_statement" => sleep().is_some_and(|seconds| {
            let condition = condition().unwrap_or_default();
            !walks_items(condition)
                && condition
                    .split_once('<')
                    .filter(|(counter, _)| is_name(counter.trim_start_matches('(').trim()))
                    .and_then(|(_, bound)| {
                        leading_number(bound.trim_start_matches('=').trim_start())
                    })
                    .is_none_or(|rounds| too_long(rounds, seconds))
        }),
        "for_statement" => sleep().is_some_and(|seconds| {
            condition().is_none_or(|condition| {
                let start = node
                    .child_by_field_name("initializer")
                    .map_or("", |start| text(start, source));
                !walks_items(condition)
                    && counted(start, condition).is_some_and(|rounds| too_long(rounds, seconds))
            })
        }),
        _ => false,
    }
}

fn is_name(word: &str) -> bool {
    word.trim_end_matches("++")
        .chars()
        .all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// `i < items.length`: the loop paces its way through a list.
fn walks_items(condition: &str) -> bool {
    condition.split_once('<').is_some_and(|(index, bound)| {
        let index = index.trim_start_matches('(').trim();
        let bound = bound.trim_start_matches('=').trim_end_matches(')').trim();
        is_name(index) && matches!(bound.rsplit_once('.'), Some((_, "length" | "size")))
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::until("until curl -s localhost:1; do sleep 2; done", true)]
    #[case::while_true("while true; do ls; sleep 5; done", true)]
    #[case::long_range("for i in {1..30}; do curl x && break; sleep 2; done", true)]
    #[case::long_seq("for i in $(seq 1 60); do sleep 1; done", true)]
    #[case::c_style("for ((i=0;i<100;i++)); do sleep 1; done", true)]
    #[case::nested_shell("timeout 90 bash -c 'until test -f x; do sleep 1; done'", true)]
    #[case::countdown("for ((i=100;i>0;i--)); do curl x && break; sleep 5; done", true)]
    #[case::backticks("for i in `seq 1 60`; do sleep 5; done", true)]
    #[case::elapsed("while [ $SECONDS -lt 60 ]; do sleep 1; done", true)]
    #[case::step_seq("for i in $(seq 0 10 60); do curl x && break; sleep 1; done", false)]
    #[case::step_range("for i in {0..60..20}; do sleep 1; done", false)]
    #[case::counter(
        "i=0; while ((i<3)); do git push && break; sleep 2; ((i++)); done",
        false
    )]
    #[case::words("for repo in a b c; do gh api $repo; sleep 10; done", false)]
    #[case::no_condition("for ((;;)); do curl x && break; sleep 5; done", true)]
    #[case::polled("while [ $(curl -s u | grep -c ok) -lt 1 ]; do sleep 2; done", true)]
    #[case::read_or(
        "while read -r l || [ -n \"$l\" ]; do post \"$l\"; sleep 1; done < f",
        false
    )]
    #[case::ifs(
        "cat f | while IFS=' ' read -r a; do post \"$a\"; sleep 1; done",
        false
    )]
    #[case::retry("for i in 1 2 3; do git push && break; sleep 2; done", false)]
    #[case::pacing("for f in *.json; do post \"$f\"; sleep 1; done", false)]
    #[case::input("cat x | while read -r line; do echo \"$line\"; sleep 1; done", false)]
    #[case::pause("sleep 2 && curl x", false)]
    #[case::quoted("echo 'while true; do sleep 1; done'", false)]
    #[case::heredoc("cat > s.sh <<'EOF'\nwhile true; do sleep 1; done\nEOF", false)]
    #[case::no_sleep("while true; do break; done", false)]
    fn shell(#[case] cmd: &str, #[case] want: bool) {
        assert_eq!(shell_waits_in_loop(cmd), want, "{cmd}");
    }

    #[rstest]
    #[case::tail("tail -f app.log", true)]
    #[case::tail_cluster("tail -fn 20 app.log", true)]
    #[case::tail_by_name("tail -n 5 --follow=name app.log", true)]
    #[case::piped_on("tail -f app.log | grep -m1 ready", true)]
    #[case::chained("make && tail -F build.log", true)]
    #[case::watch("watch -n 5 ls", true)]
    #[case::wrapped("nice tail -f app.log", true)]
    #[case::nested("bash -c 'tail -f app.log'", true)]
    #[case::long_timeout("timeout 5m tail -f app.log", true)]
    #[case::no_limit("timeout 0 tail -f app.log", true)]
    #[case::journal("journalctl -fu nginx", true)]
    #[case::kube("kubectl -n a logs -f pod/x", true)]
    #[case::compose("docker compose logs --follow", true)]
    #[case::kernel("dmesg -w", true)]
    #[case::pager("less +F app.log", true)]
    #[case::inotify("inotifywait -e modify f", true)]
    #[case::monitor("inotifywait -m -t 5 d", true)]
    #[case::path_watch("/usr/bin/watch -n 5 ls", true)]
    #[case::wrapper_watch("nix develop -c 'watch ls'", true)]
    #[case::inner_timeout("watch -n 5 timeout 3 curl -s localhost", true)]
    #[case::compose_binary("docker-compose logs -f", true)]
    #[case::kube_get("kubectl get pods -w", true)]
    #[case::oc_get("oc get pods --watch", true)]
    #[case::wrapper_bounded("nix develop -c 'timeout 30 tail -f app.log'", false)]
    #[case::background("docker logs -f web > w.log 2>&1 & ./smoke.sh", false)]
    #[case::lookup("command -v inotifywait", false)]
    #[case::help("inotifywait --help", false)]
    #[case::clustered_limit("inotifywait -qt 30 -e modify f", false)]
    #[case::attached_limit("inotifywait -t30 f", false)]
    #[case::grep_count("grep -c 'tail -f x' notes", false)]
    #[case::cursor("journalctl -cfoo", false)]
    #[case::bounded("timeout 60 tail -f app.log", false)]
    #[case::bounded_shell("timeout -k 5 30 bash -c 'tail -f app.log'", false)]
    #[case::event_limit("inotifywait -t 30 f", false)]
    #[case::last_lines("tail -n 40 app.log", false)]
    #[case::drains_a_pipe("make test 2>&1 | tail -f -n 40", false)]
    #[case::build("make -j8 release", false)]
    #[case::test_run("overbridge check app -- make check", false)]
    #[case::package_script("pnpm watch", false)]
    #[case::script_file("node scripts/watch.js", false)]
    #[case::apply("kubectl apply -f x.yml", false)]
    #[case::past_logs("docker logs -n 20 web", false)]
    #[case::unit("journalctl -ufoo", false)]
    #[case::quoted("echo 'tail -f app.log'", false)]
    #[case::heredoc("cat > s.sh <<'EOF'\ntail -f x\nEOF", false)]
    #[case::shell_argument("watch -n 5 bash -c 'date'", true)]
    #[case::help_for_the_script("bash -c 'tail -f app.log' --help", true)]
    #[case::help_for_the_watched("watch -n 1 make --help", true)]
    #[case::watch_help("watch --help", false)]
    #[case::called_function("logs() { tail -f app.log; }; logs", true)]
    #[case::nested_function("a() { tail -f x; }; b() { a; }; b", true)]
    #[case::uncalled_function("logs() { tail -f app.log; }; make test", false)]
    #[case::stdin_file("tail -f < app.log", true)]
    #[case::stdin_null("tail -f < /dev/null", false)]
    #[case::stdin_build("tail -f < <(make test)", false)]
    #[case::watch_value("kubectl get pods --watch=true", true)]
    #[case::watch_only_value("oc get pods --watch-only=true", true)]
    #[case::watch_off("kubectl get pods --watch=false", false)]
    #[case::short_watch_off("kubectl get pods -w=false", false)]
    #[case::dashed_file("tail -f -- -app.log", true)]
    #[case::dashed_stdin("make test | tail -f -- -", false)]
    #[case::split_name("t'a'il -f app.log", true)]
    #[case::dash("dash -c 'tail -f app.log'", true)]
    #[case::ksh("ksh -c 'tail -f app.log'", true)]
    #[case::help_past_value("watch -n 5 --help", false)]
    #[case::timeout_as_argument("bash -c 'tail -f app.log' timeout 30", true)]
    #[case::tag_named_logs("docker build -t logs -f Dockerfile .", false)]
    #[case::context_named_logs("kubectl --context logs apply -f x.yml", false)]
    #[case::compose_file("docker compose -f c.yml logs -f", true)]
    #[case::container_logs("docker container logs -f web", true)]
    #[case::retry_only("tail --retry app.log", false)]
    #[case::certificate_flag("kubectl --certificate-authority ca.crt logs -f pod/x", true)]
    #[case::tls_flag("docker --tlscacert ca.pem logs -f web", true)]
    #[case::printed_shell("echo bash -c 'tail -f app.log'", false)]
    fn watches(#[case] cmd: &str, #[case] want: bool) {
        assert_eq!(shell_only_watches(cmd, Vocabulary::new(&[])), want, "{cmd}");
    }

    #[rstest]
    #[case::long("await sleep(60_000)", Some(ScriptWait::Long))]
    #[case::product("await sleep(2 * 60 * 1000)", Some(ScriptWait::Long))]
    #[case::promise("await new Promise(r => setTimeout(r, 45000))", Some(ScriptWait::Long))]
    #[case::while_loop(
        "while (!ok) { await sleep(500); ok = await f() }",
        Some(ScriptWait::Loop)
    )]
    #[case::forever("for (;;) { await $`sleep 5` }", Some(ScriptWait::Loop))]
    #[case::counted(
        "for (let i = 0; i < 60; i++) await sleep(1000)",
        Some(ScriptWait::Loop)
    )]
    #[case::countdown(
        "for (let i = 60; i > 0; i--) await sleep(1000)",
        Some(ScriptWait::Loop)
    )]
    #[case::deadline("while (Date.now() < end) await sleep(500)", Some(ScriptWait::Loop))]
    #[case::walk(
        "while (i < tabs.length) { await click(tabs[i++]); await sleep(500) }",
        None
    )]
    #[case::time_limit(
        "await Promise.race([work(), new Promise((_, rej) => setTimeout(() => rej(new Error('t')), 60000))])",
        None
    )]
    #[case::block_body(
        "await new Promise(r => setTimeout(() => { r() }, 60000))",
        Some(ScriptWait::Long)
    )]
    #[case::polled(
        "while ((await count()) < 1) await sleep(1000)",
        Some(ScriptWait::Loop)
    )]
    #[case::resolved(
        "await new Promise(done => setTimeout(() => done(), 45000))",
        Some(ScriptWait::Long)
    )]
    #[case::retry("for (let i = 0; i < 3; i++) await sleep(2000)", None)]
    #[case::pacing("for (const tab of tabs) { await click(tab); await sleep(500) }", None)]
    #[case::items("for (let i = 0; i < tabs.length; i++) await sleep(500)", None)]
    #[case::settle("await sleep(2000)", None)]
    #[case::timer("const t = setTimeout(() => stop(), 600000)", None)]
    #[case::quoted("await write('a.js', 'while (1) await sleep(60000)')", None)]
    #[case::comment("// await sleep(60000)", None)]
    fn script(#[case] code: &str, #[case] want: Option<ScriptWait>) {
        assert_eq!(script_wait(code), want, "{code}");
    }
}
