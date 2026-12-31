//! What the guard's text rules should read of a command: data-only text removed.

use std::sync::LazyLock;

use regress::Regex;

use crate::ast;
use crate::comments::blank_comment_quotes;
use crate::js::{self, group, is_match, re, replace_with, sub, trim, trim_end, words};

/// Their heredoc body runs as commands, so it stays visible.
const CODE_RECEIVERS: [&str; 11] = [
    "sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "eval", "source", ".",
];

/// Text piped to these runs as code. Regex source, to embed in larger patterns.
macro_rules! code_pipe {
    () => {
        r"\|(?!\|)\s*(?:\S*/)?(?:sh|bash|zsh|dash|ksh|fish|csh|tcsh|eval|source|xargs|env|sudo|doas|ssh|exec)\b"
    };
}

macro_rules! data_flags {
    () => {
        r"(?<![\w-])(?:-m|--message|--body|--title|--comment|--notes|--description|--subject|--why|--diff|--reaches|--undo)"
    };
}

static CODE_PIPE: LazyLock<Regex> = LazyLock::new(|| re(code_pipe!(), ""));
static SPLIT_BEFORE: LazyLock<Regex> = LazyLock::new(|| re(r"[;&|(`]|\$\(", "g"));
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| re(r"^\w+=", ""));
static BACKTICKED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        concat!("(", data_flags!(), r#")(?:=|\s+)"((?:[^"\\]|\\[\s\S])*)""#),
        "g",
    )
});
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| re(r"\\[\s\S]", "g"));
static BACKTICK_PAIR: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`]*`", ""));
static DATA_FLAG_BEFORE: LazyLock<Regex> =
    LazyLock::new(|| re(concat!(data_flags!(), r"(?:=|\s+)$"), ""));
static CD: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"^\s*(?:[({]\s*)*(?:(?:builtin|command)\s+)?(?:cd|pushd)\s+(?:(?:-[LPe@n]+|--)\s+)*("[^"]*"|'[^']*'|(?:\$\([^()]*\)|[^\s;&|()<>])+)(?:\s*(?:\d*>>?|&>>?|<)&?\s*[^\s;&|()<>]+)*\s*[)}]*\s*$"#,
        "",
    )
});
static AFTER_REDIRECT: LazyLock<Regex> = LazyLock::new(|| re(r"[<>][&|]?\s*$", ""));
static WRAPPED: LazyLock<Regex> = LazyLock::new(|| re(r#"^(["'])(.*)\1$"#, ""));
static EXPANDS: LazyLock<Regex> = LazyLock::new(|| re(r"[$`*?{}]", ""));
static SCRIPT_CARRIER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:-[A-Za-z]*[ce]|--run|--command|--eval|--print|eval|exec)$",
        "",
    )
});
static ROOTED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:~|/)", ""));
static PARENT: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|/)\.\.(?:/|$)", ""));
static HAS_WS: LazyLock<Regex> = LazyLock::new(|| re(r"\s", ""));

fn basename(word: &str) -> &str {
    word.rfind('/')
        .map_or(word, |index| js::from(word, index.saturating_add(1)))
}

/// `w.replace(/^['"]|['"]$/g, "")`
fn unquote_ends(word: &str) -> &str {
    let word = word.strip_prefix(['\'', '"']).unwrap_or(word);

    word.strip_suffix(['\'', '"']).unwrap_or(word)
}

/// An unclear receiver counts as one that executes, so the body stays visible.
/// Whether the rest of the line pipes this command into a shell or other code receiver: its first operator is that pipe.
fn piped_to_code(rest: &str) -> bool {
    let Some(pipe) = rest
        .find([';', '&', '|', '\n'])
        .map(|at| js::from(rest, at))
    else {
        return false;
    };
    let Some(word) = pipe.strip_prefix('|') else {
        return false;
    };
    // the pattern reads no further than the first word after the pipe
    let word = word.trim_start_matches(js::is_ws);
    let past = word.find(js::is_ws).map_or("", |at| js::from(word, at));
    let head = sub(pipe, 0, pipe.len().saturating_sub(past.len()));

    CODE_PIPE.find(head).is_some_and(|found| found.start() == 0)
}

/// The end of `text` a pattern anchored there can match in: its trailing whitespace and about `reach` bytes before it.
/// Matching the whole prefix of every quoted string costs the square of the command's length.
fn tail(text: &str, reach: usize) -> &str {
    let from = trim_end(text).len().saturating_sub(reach);
    let from = (0..=from)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);

    js::from(text, from)
}

/// Longer than `--description=` and the character before it.
const DATA_FLAG_REACH: usize = 32;
/// Longer than `>&`.
const REDIRECT_REACH: usize = 4;

fn receives_code(before: &str, after: &str) -> bool {
    if is_match(&CODE_PIPE, after) {
        return true;
    }

    let last = SPLIT_BEFORE
        .find_iter(before)
        .last()
        .map_or(before, |found| js::from(before, found.end()));
    let mut seen = false;

    for word in words(last) {
        if ASSIGNMENT.find(word).is_some() {
            continue;
        }

        seen = true;

        if CODE_RECEIVERS.contains(&basename(unquote_ends(word))) {
            return true;
        }
    }

    !seen
}

/// Removes only data heredocs (`cat`, `python3 -`, `git commit -F -`); the terminator line stays.
#[must_use]
pub fn strip_heredocs(cmd: &str) -> String {
    let Some(found) = ast::heredocs(cmd) else {
        return cmd.to_owned();
    };
    let mut data: Vec<std::ops::Range<usize>> = Vec::new();

    for heredoc in found {
        let head = cmd.get(..heredoc.operator.start).unwrap_or_default();
        let before = head
            .rfind('\n')
            .map_or(head, |index| js::from(head, index.saturating_add(1)));
        let tail = js::from(cmd, heredoc.operator.end);
        let after = tail.split('\n').next().unwrap_or_default();

        if !receives_code(before, after) {
            data.push(heredoc.body_rows);
        }
    }

    cmd.split('\n')
        .enumerate()
        .filter(|(row, _)| !data.iter().any(|rows| rows.contains(row)))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Command substitutions are kept, since they run.
fn blank(quoted: &ast::Quoted, text: &str) -> String {
    if js::from(text, quoted.span.start).starts_with('\'') {
        return "''".to_owned();
    }

    let kept: Vec<&str> = quoted
        .substitutions
        .iter()
        .filter_map(|range| text.get(range.clone()))
        .collect();

    format!("\"{}\"", kept.join(" "))
}

/// The first message flag (`-m`, `--body`, `--title`...) whose double-quoted value holds a backtick pair.
pub fn backticked_data(cmd: &str) -> Option<String> {
    let stripped = strip_heredocs(cmd);

    BACKTICKED.find_iter(&stripped).find_map(|found| {
        let value = group(&found, &stripped, 2)?;
        let bare = replace_with(&ESCAPE, value, true, |_| String::new());

        if is_match(&BACKTICK_PAIR, &bare) {
            group(&found, &stripped, 1).map(str::to_owned)
        } else {
            None
        }
    })
}

fn blank_where(text: &str, pick: impl Fn(&ast::Quoted) -> bool) -> String {
    let Some(found) = ast::quoted(text, piped_to_code) else {
        return text.to_owned();
    };
    let mut out = String::new();
    let mut done = 0;

    for quoted in found {
        if quoted.span.start < done || !pick(&quoted) {
            continue;
        }

        out.push_str(text.get(done..quoted.span.start).unwrap_or_default());
        out.push_str(&blank(&quoted, text));
        done = quoted.span.end;
    }

    out.push_str(js::from(text, done));
    out
}

/// Removes data heredoc bodies, message flag values and `echo`/`printf` strings.
#[must_use]
pub fn shell_view(cmd: &str) -> String {
    let stripped = strip_heredocs(cmd);
    let blanked = blank_where(&stripped, |quoted| {
        let before = stripped.get(..quoted.span.start).unwrap_or_default();

        if is_match(&DATA_FLAG_BEFORE, tail(before, DATA_FLAG_REACH)) {
            return true;
        }

        // text piped to a shell runs
        matches!(quoted.command.as_deref(), Some("echo" | "printf")) && !quoted.piped
    });

    blank_comment_quotes(&blanked)
}

/// The folder a leading `cd` in one simple command moves to, as written; none for no `cd`, an option-only one or a
/// target that expands.
pub fn cd_target(piece: &str) -> Option<String> {
    let found = CD.find(piece)?;
    let raw = group(&found, piece, 1)?;
    let target = WRAPPED
        .find(raw)
        .and_then(|word| group(&word, raw, 2))
        .unwrap_or(raw);

    if target.is_empty() || target == "-" || is_match(&EXPANDS, target) {
        None
    } else {
        Some(target.to_owned())
    }
}

/// Whether `piece` is a `cd` whose folder the guard cannot name (`cd "$(pwd)/.."`, `cd ../*`, `cd -`): what follows
/// runs somewhere unknown.
#[must_use]
pub fn cd_unresolved(piece: &str) -> bool {
    CD.find(piece).is_some() && cd_target(piece).is_none()
}

/// For the path scan only: a quoted phrase is no path, so it is blanked.
#[must_use]
pub fn path_view(view: &str) -> String {
    blank_where(view, |quoted| {
        let span = view.get(quoted.span.clone()).unwrap_or_default();
        let inner = sub(span, 1, span.len().saturating_sub(1));
        let first = words(trim(inner)).next().unwrap_or("");

        if !is_match(&HAS_WS, inner)
            || is_match(&ROOTED, first)
            || is_match(&PARENT, first)
            || is_match(
                &AFTER_REDIRECT,
                tail(sub(view, 0, quoted.span.start), REDIRECT_REACH),
            )
        {
            return false;
        }

        // a phrase piped into a shell runs
        if piped_to_code(js::from(view, quoted.span.end)) {
            return false;
        }

        let previous = trim_end(sub(view, 0, quoted.span.start))
            .rsplit(js::is_ws)
            .next()
            .unwrap_or("");

        !is_match(&SCRIPT_CARRIER, previous)
    })
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::{shell_view, strip_heredocs};

    #[rstest]
    #[case::inexact_terminator("cat <<'PY'\nx\nPY & ls", "cat <<'PY'\nx\nPY & ls")]
    #[case::blank_body("cat <<E\n\nE", "cat <<E\nE")]
    #[case::code_receiver("bash <<E\nrm x\nE", "bash <<E\nrm x\nE")]
    #[case::early_delimiter("cat <<E\n$(\nE\nrm x\n)\nE", "cat <<E\n$(\nE\nrm x\n)\nE")]
    fn strips(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(strip_heredocs(cmd), want);
    }

    #[rstest]
    #[case::pipe_inside_quotes("echo 'a | bash' > f", "echo '' > f")]
    #[case::piped_to_a_shell("echo 'rm x' | sh", "echo 'rm x' | sh")]
    #[case::assignment_is_not_an_argument("X=\"q v\" printf a", "X=\"q v\" printf a")]
    #[case::unparsed("echo 'x", "echo 'x")]
    #[case::brace_group_piped("{ echo 'rm x'; } | sh", "{ echo 'rm x'; } | sh")]
    #[case::loop_piped(
        "for i in 1; do echo 'rm x'; done | sh",
        "for i in 1; do echo 'rm x'; done | sh"
    )]
    #[case::function_body("f() { echo 'rm x'; }; f | sh", "f() { echo 'rm x'; }; f | sh")]
    #[case::nested_substitution("echo \"a $( (rm x; ls) )\"", "echo \"$( (rm x; ls) )\"")]
    fn views(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(shell_view(cmd), want);
    }

    // each pattern sees only the text next to the quote, so the far edge of that window has its own case
    #[rstest]
    #[case::longest_flag(
        "gh repo edit a-long-argument --description='x'",
        "gh repo edit a-long-argument --description=''"
    )]
    #[case::flag_far_from_its_value(
        "git commit -m                                        'x'",
        "git commit -m                                        ''"
    )]
    #[case::flag_inside_a_word(
        "git commit some-long-argument-before-m 'x'",
        "git commit some-long-argument-before-m 'x'"
    )]
    #[case::multibyte_before_the_window(
        "echo ééééééééééééééééééé 'rm x' | sh",
        "echo ééééééééééééééééééé 'rm x' | sh"
    )]
    #[case::piped_to_a_path(
        "echo 'rm x' | /usr/bin/env-of-a-kind/bash -s",
        "echo 'rm x' | /usr/bin/env-of-a-kind/bash -s"
    )]
    #[case::or_is_no_pipe("echo 'rm x' || sh", "echo '' || sh")]
    fn reads_the_words_next_to_a_quote(#[case] cmd: &str, #[case] want: &str) {
        assert_eq!(shell_view(cmd), want);
    }
}
