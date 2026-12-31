//! What a Bash call is, for history and the status line: class, label, command group and action label.

use std::sync::LazyLock;

use ob_shellview::js::{self, group, is_match, trim};
use ob_shellview::running_segment;
use regress::Regex;

use crate::providers::PROVIDERS;
use crate::util::cut;

const PASSIVE: &[&str] = &[
    "sed", "awk", "rg", "grep", "fd", "find", "cat", "bat", "ls", "eza", "head", "tail", "wc",
    "echo", "printf", "jq", "yq", "sleep", "cp", "mv", "rm", "mkdir", "touch", "diff", "sort",
    "uniq", "tee", "stat", "file", "read",
];
const INTERPRETERS: &[&str] = &["python3", "python", "node"];
const SUBCOMMAND_PROGRAMS: &[&str] = &[
    "git",
    "gh",
    "cargo",
    "nix",
    "docker",
    "kubectl",
    "systemctl",
    "go",
    "rustup",
    "brew",
    "terraform",
    "helm",
    "overbridge",
    "tmux",
];
/// Task runners no provider owns.
const TASK_RUNNERS: &[&str] = &["just", "make", "task", "mise"];
const VALUE_FLAGS: &[&str] = &[
    "-C",
    "-f",
    "-d",
    "-w",
    "--justfile",
    "--working-directory",
    "--directory",
    "-j",
    "-E",
    "-l",
    "--file",
    "--filter",
    "--cwd",
    "--prefix",
    "--workspace",
    "--set",
];
const EXEC_WORDS: &[&str] = &["run", "x", "exec", "dlx"];

static CLASS_PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        ("git", js::re(r"^\s*(git|gh)\b", "")),
        (
            "typecheck",
            js::re(r"\b(typecheck|tsc|mypy|pyright|type-check)\b", ""),
        ),
        (
            "lint",
            js::re(r"\b(lint|eslint|clippy|ruff|biome|shellcheck|statix)\b", ""),
        ),
        (
            "format",
            js::re(r"\b(fmt|format|prettier|rustfmt|nixfmt|treefmt)\b", ""),
        ),
        (
            "test",
            js::re(r"\b(test|tests|vitest|jest|pytest|spec|e2e)\b", ""),
        ),
        (
            "build",
            js::re(
                r"\b(build|compile|bundle|nix build|cargo build|webpack|vite)\b",
                "",
            ),
        ),
    ]
});
static MODULE_OR_TEST_FLAG: LazyLock<Regex> = LazyLock::new(|| js::re(r"\s(-m|--test)\b", ""));
static SHELL_CALL: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r#"^(?:cd\s+\S+\s*&&\s*)?(bash|sh|zsh)\s+-[a-z]*c\s+(?:"([^"]*)"|'([^']*)')\s*$"#,
        "",
    )
});
static SUBCOMMAND: LazyLock<Regex> = LazyLock::new(|| js::re(r"^[a-z][a-z0-9:_-]*$", ""));
static PROGRAM_NAME: LazyLock<Regex> = LazyLock::new(|| js::re(r"^[\w.+-]+$", ""));
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| js::re(r"^\w+=", ""));
static LABEL_STOP: LazyLock<Regex> = LazyLock::new(|| js::re(r#"[=:'"$]"#, ""));
static TASK_STOP: LazyLock<Regex> = LazyLock::new(|| js::re(r#"[='"$]"#, ""));

fn is_assignment(word: &str) -> bool {
    is_match(&ASSIGNMENT, word)
}

fn runs_tasks(program: &str) -> bool {
    TASK_RUNNERS.contains(&program) || PROVIDERS.vocabulary().runs_named_tasks(program)
}

fn classify_command(command: &str) -> &'static str {
    CLASS_PATTERNS
        .iter()
        .find(|(_, re)| is_match(re, command))
        .map_or("other", |(name, _)| name)
}

fn program_of(segment: &str) -> String {
    js::words(segment)
        .find(|word| !is_assignment(word))
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

/// A file tool is `other` even when a path says `test`; the rest go by `classify_command`.
pub(crate) fn bash_class(command: &str) -> &'static str {
    let running = running_segment(command);
    let program = program_of(&running);

    if INTERPRETERS.contains(&program.as_str()) {
        return if is_match(&MODULE_OR_TEST_FLAG, &running) {
            classify_command(&running)
        } else {
            "other"
        };
    }

    if PASSIVE.contains(&program.as_str()) {
        "other"
    } else {
        classify_command(&running)
    }
}

fn command_label(command: &str) -> String {
    let all: Vec<&str> = js::words(command).collect();
    let start = all
        .iter()
        .position(|word| !is_assignment(word))
        .unwrap_or(all.len());
    let mut label: Vec<&str> = Vec::new();

    for word in all.iter().skip(start) {
        if word.starts_with('-') || is_match(&LABEL_STOP, word) || label.len() == 4 {
            break;
        }
        label.push(word);
    }

    label.join(" ")
}

fn runner_args<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut iter = words.iter();

    while let Some(word) = iter.next() {
        if VALUE_FLAGS.contains(word) {
            iter.next();
        } else if !word.starts_with('-') {
            out.push(*word);
        }
    }

    out
}

/// The group a command belongs to: the task a runner runs, else its label.
pub(crate) fn command_group(command: &str) -> String {
    let words: Vec<&str> = js::words(command)
        .filter(|word| !is_assignment(word))
        .collect();
    let at = words
        .iter()
        .position(|word| runs_tasks(word) || PROVIDERS.vocabulary().is_package_manager(word));

    if let Some(at) = at {
        let rest = runner_args(words.get(at.saturating_add(1)..).unwrap_or_default());
        let runner = words.get(at).copied().unwrap_or("");
        let task = if PROVIDERS.vocabulary().is_package_manager(runner)
            && rest.first().is_some_and(|word| EXEC_WORDS.contains(word))
        {
            rest.get(1)
        } else {
            rest.first()
        };

        if let Some(task) = task.filter(|task| !task.is_empty() && !is_match(&TASK_STOP, task)) {
            return (*task).to_owned();
        }
    }

    let label = command_label(&words.join(" "));

    if !label.is_empty() {
        return label;
    }

    js::words(trim(command)).next().unwrap_or("?").to_owned()
}

/// What a Bash call is, for display: the program and, for a runner or a subcommand program, the task or subcommand.
pub(crate) fn bash_label(command: &str) -> String {
    if let Some(found) = SHELL_CALL.find(trim(command)) {
        let text = trim(command);
        let shell = group(&found, text, 1).unwrap_or("");
        let inner = bash_label(
            group(&found, text, 2)
                .or_else(|| group(&found, text, 3))
                .unwrap_or(""),
        );

        return if inner.is_empty() {
            shell.to_owned()
        } else {
            format!("{shell} -c {inner}")
        };
    }

    let running = running_segment(command);
    let words: Vec<&str> = js::words(&running)
        .filter(|word| !is_assignment(word))
        .collect();
    let program = program_of(&running);

    if !is_match(&PROGRAM_NAME, &program) {
        return String::new();
    }

    if runs_tasks(&program) || PROVIDERS.vocabulary().is_package_manager(&program) {
        let task = command_group(&running);

        return if is_match(&SUBCOMMAND, &task) && task != program {
            format!("{program} {task}")
        } else {
            program
        };
    }

    match words.get(1) {
        Some(sub)
            if SUBCOMMAND_PROGRAMS.contains(&program.as_str()) && is_match(&SUBCOMMAND, sub) =>
        {
            format!("{program} {sub}")
        }
        _ => program,
    }
}

/// Whether a Bash `command` is a check run through the queue.
pub(crate) fn is_check_command(command: &str) -> bool {
    static CHECK: LazyLock<Regex> =
        LazyLock::new(|| js::re(r"^\s*(?:\w+=\S*\s+)*overbridge\s+check\b", ""));

    is_match(&CHECK, command)
}

fn safe(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
            out.push(ch);
            gap = false;
        } else if !gap {
            out.push('-');
            gap = true;
        }
    }

    out.trim_matches('-').to_owned()
}

fn check_name(command: &str) -> String {
    match command.split_once(" -- ") {
        Some((_, rest)) if !rest.is_empty() => safe(&command_group(rest)),
        _ if command.contains("--changed") => "changed".to_owned(),
        _ => "queue".to_owned(),
    }
}

/// The call the status line shows: the tool, a Bash call as its program or check, a Skill as its skill.
pub(crate) fn action_of(
    tool: Option<&str>,
    command: Option<&str>,
    skill: Option<&str>,
) -> Option<String> {
    let tool = tool?;
    let limit = |text: String| cut(&text, 40);

    if tool == "Bash" {
        let Some(command) = command else {
            return Some("Bash".to_owned());
        };

        if is_check_command(command) {
            return Some(limit(format!("checking:{}", check_name(command))));
        }

        let label = bash_label(command);
        let program = safe(label.split(' ').next().unwrap_or(""));

        return Some(if program.is_empty() {
            "Bash".to_owned()
        } else {
            limit(format!("Bash:{program}"))
        });
    }

    if let Some(skill) = skill.filter(|text| tool == "Skill" && !safe(text).is_empty()) {
        return Some(limit(format!("Skill:{}", safe(skill))));
    }

    if tool.starts_with("mcp__") {
        return Some(limit(format!(
            "mcp:{}",
            safe(tool.rsplit("__").next().unwrap_or(""))
        )));
    }

    let name = safe(tool);

    (!name.is_empty()).then(|| limit(name))
}

/// The names the class table knows, so a test can check `bash_class` only returns them.
#[cfg(test)]
pub(crate) fn class_names() -> std::collections::HashSet<&'static str> {
    CLASS_PATTERNS
        .iter()
        .map(|(name, _)| *name)
        .chain(["other"])
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("ls", "other")]
    #[case("cargo test -p ob-hook", "test")]
    #[case("git status", "git")]
    #[case("rg test src", "other")]
    #[case("python3 -m pytest", "test")]
    #[case("python3 script.py", "other")]
    #[case("cd x && bun run lint", "lint")]
    fn class_of(#[case] command: &str, #[case] class: &str) {
        assert_eq!(bash_class(command), class);
        assert!(
            class_names().contains(class),
            "class is one the table can give"
        );
    }

    #[rstest]
    #[case("ls", "ls")]
    #[case("git status --short", "git status")]
    #[case("just check", "just check")]
    #[case("bun run lint", "bun lint")]
    #[case("API_TOKEN=x cargo clippy", "cargo clippy")]
    #[case("cd d && bash -c 'git log'", "bash -c git log")]
    #[case("$weird", "")]
    fn label_of(#[case] command: &str, #[case] label: &str) {
        assert_eq!(bash_label(command), label);
    }

    #[rstest]
    #[case(Some("Bash"), Some("ls -la"), None, Some("Bash:ls"))]
    #[case(
        Some("Bash"),
        Some("overbridge check app -- vitest run"),
        None,
        Some("checking:vitest-run")
    )]
    #[case(
        Some("Bash"),
        Some("overbridge check app -- pnpm lint"),
        None,
        Some("checking:lint")
    )]
    #[case(
        Some("Bash"),
        Some("overbridge check app --changed"),
        None,
        Some("checking:changed")
    )]
    #[case(
        Some("Bash"),
        Some("overbridge check app"),
        None,
        Some("checking:queue")
    )]
    #[case(Some("Bash"), None, None, Some("Bash"))]
    #[case(Some("Skill"), None, Some("ship pr"), Some("Skill:ship-pr"))]
    #[case(Some("mcp__overbridge__status"), None, None, Some("mcp:status"))]
    #[case(Some("Read"), None, None, Some("Read"))]
    #[case(None, None, None, None)]
    #[case(Some("We ird"), None, None, Some("We-ird"))]
    #[case(
        Some(
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
        ),
        None,
        None,
        Some("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx")
    )]
    fn action(
        #[case] tool: Option<&str>,
        #[case] cmd: Option<&str>,
        #[case] skill: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(action_of(tool, cmd, skill).as_deref(), want);
    }
}
