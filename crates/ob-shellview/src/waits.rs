//! Sleeps used as a wait, in a shell command or a REPL script.
//!
//! A `while` or `until` loop with a sleep waits for a condition, and so does a counted loop that can
//! sleep [`LONG_WAIT_SECONDS`] or more. A loop over items only paces its work.

use tree_sitter::{Language, Node, Parser};

use crate::ast::{children, text, tree_of};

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
            "while_statement" => !reads_input(node, cmd) && shell_longest(node, cmd).is_some(),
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
        .position(|word| matches!(word.rsplit('/').next(), Some("bash" | "sh" | "zsh")))?;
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
            text(condition, source)
                .split_whitespace()
                .find(|word| !word.contains('='))
                == Some("read")
        })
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

/// The rounds of a `for` loop over a numeric range or literal words, else `None`.
fn shell_rounds(node: Node<'_>, source: &str) -> Option<u32> {
    let header = text(node, source).split(['\n', ';']).next()?;
    if node.kind() == "c_style_for_statement" {
        let whole = text(node, source);
        let bound = whole
            .split_once('<')?
            .1
            .trim_start_matches('=')
            .trim_start();
        return leading_number(bound);
    }

    let list = header.split_once(" in ")?.1.trim();
    if let Some(range) = list
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        let (from, to) = range.split_once("..")?;
        return rounds_between(from, to.split("..").next()?);
    }
    if let Some(args) = list
        .strip_prefix("$(seq ")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let words: Vec<&str> = args.split_whitespace().collect();
        return match words.as_slice() {
            [to] => to.parse().ok(),
            [from, to] | [from, _, to] => rounds_between(from, to),
            _ => None,
        };
    }

    (!list.contains(['$', '*', '?', '`', '{']))
        .then(|| u32::try_from(list.split_whitespace().count()).ok())
        .flatten()
}

fn rounds_between(from: &str, to: &str) -> Option<u32> {
    let (from, to): (u32, u32) = (from.parse().ok()?, to.parse().ok()?);
    from.abs_diff(to).checked_add(1)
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
        "setTimeout" if in_promise(node, source) => args.get(1),
        _ => return None,
    }?;

    Some(number(*delay, source).map_or(1.0, |ms| ms / 1000.0))
}

fn in_promise(node: Node<'_>, source: &str) -> bool {
    std::iter::successors(node.parent(), Node::parent).any(|parent| {
        parent.kind() == "new_expression"
            && parent
                .child_by_field_name("constructor")
                .is_some_and(|made| text(made, source) == "Promise")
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

    match node.kind() {
        "while_statement" | "do_statement" => sleep().is_some(),
        "for_statement" => sleep().is_some_and(|seconds| {
            node.child_by_field_name("condition")
                .filter(|condition| condition.kind() != "empty_statement")
                .is_none_or(|condition| {
                    text(condition, source)
                        .split_once('<')
                        .and_then(|(_, bound)| {
                            leading_number(bound.trim_start_matches('=').trim_start())
                        })
                        .is_some_and(|rounds| too_long(rounds, seconds))
                })
        }),
        _ => false,
    }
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
