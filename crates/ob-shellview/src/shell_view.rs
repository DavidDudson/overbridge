//! What the guard's text rules should read of a command: data-only text removed.

use std::sync::LazyLock;

use regress::Regex;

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
        r"(?<![\w-])(?:-m|--message|--body|--title|--comment|--notes|--description|--subject|--why|--diff)"
    };
}

macro_rules! quoted {
    () => {
        r#""(?:[^"\\]|\\[\s\S])*"|'[^']*'"#
    };
}

static CODE_PIPE: LazyLock<Regex> = LazyLock::new(|| re(code_pipe!(), ""));
static CODE_PIPE_AFTER: LazyLock<Regex> =
    LazyLock::new(|| re(concat!(r"^[^;&|\n]*", code_pipe!()), ""));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(quoted!(), "g"));
static SUBSTITUTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"\$\((?:[^()]|\([^()]*\))*\)|`[^`]*`", "g"));
static SPLIT_BEFORE: LazyLock<Regex> = LazyLock::new(|| re(r"[;&|(`]|\$\(", "g"));
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| re(r"^\w+=", ""));
static HEREDOC_OP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?<!<)<<(-?)\s*(?:'([^']*)'|"([^"]*)"|\\?([A-Za-z_]\w*))"#,
        "g",
    )
});
static BACKTICKED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        concat!("(", data_flags!(), r#")(?:=|\s+)"((?:[^"\\]|\\[\s\S])*)""#),
        "g",
    )
});
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| re(r"\\[\s\S]", "g"));
static ESCAPE_DOT: LazyLock<Regex> = LazyLock::new(|| re(r"\\.", "g"));
static BACKTICK_PAIR: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`]*`", ""));
static FLAGGED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        concat!("(", data_flags!(), r"(?:=|\s+))(", quoted!(), ")"),
        "g",
    )
});
static PRINTED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        concat!(
            r"((?:^|[;&|\n(]\s*)(?:echo|printf)\b)([^;&|\n]*)(",
            code_pipe!(),
            ")?"
        ),
        "g",
    )
});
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

/// A `<<` inside an open quote is text.
fn inside_quote(prefix: &str) -> bool {
    // a command substitution opens a fresh quoting context
    let sub_at = [prefix.rfind("$("), prefix.rfind('`')]
        .into_iter()
        .flatten()
        .max();
    let tail = sub_at.map_or(prefix, |index| js::from(prefix, index.saturating_add(1)));
    let bare = replace_with(&ESCAPE_DOT, tail, true, |_| String::new());

    bare.matches('\'').count() % 2 == 1 || bare.matches('"').count() % 2 == 1
}

/// A `<<-` heredoc ignores leading tabs.
fn terminator_at(lines: &[&str], from: usize, word: &str, tabs: bool) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, line)| {
            (if tabs {
                line.trim_start_matches('\t')
            } else {
                line
            }) == word
        })
        .map(|(index, _)| index)
}

fn lines_in<'a>(lines: &'a [&'a str], from: usize, to: usize) -> &'a [&'a str] {
    lines.get(from..to).unwrap_or_default()
}

/// Removes only data heredocs (`cat`, `python3 -`, `git commit -F -`); the terminator line stays.
pub fn strip_heredocs(cmd: &str) -> String {
    let lines: Vec<&str> = cmd.split('\n').collect();
    let mut out: Vec<&str> = Vec::new();
    let mut index = 0;

    while let Some(&line) = lines.get(index) {
        out.push(line);

        let mut next = index.saturating_add(1);
        let mut stop = false;

        for op in HEREDOC_OP.find_iter(line) {
            let before = sub(line, 0, op.start());
            let earlier = out.get(..out.len().saturating_sub(1)).unwrap_or_default();
            let prefix = if earlier.is_empty() {
                before.to_owned()
            } else {
                format!("{}\n{before}", earlier.join("\n"))
            };

            // quote state runs across lines: an earlier open quote makes this << text
            if inside_quote(&prefix) {
                continue;
            }

            let word = group(&op, line, 2)
                .or_else(|| group(&op, line, 3))
                .or_else(|| group(&op, line, 4))
                .unwrap_or("");
            let tabs = group(&op, line, 1) == Some("-");

            let Some(end) = terminator_at(&lines, next, word, tabs) else {
                stop = true;
                break;
            };

            if receives_code(before, js::from(line, op.end())) {
                out.extend_from_slice(lines_in(&lines, next, end));
            }

            out.extend(lines.get(end).copied());
            next = end.saturating_add(1);
        }

        if stop {
            out.extend_from_slice(lines.get(index.saturating_add(1)..).unwrap_or_default());

            break;
        }

        index = next;
    }

    out.join("\n")
}

/// Command substitutions are kept, since they run.
fn blank(span: &str) -> String {
    if span.starts_with('\'') {
        return "''".to_owned();
    }

    let kept: Vec<&str> = SUBSTITUTION
        .find_iter(span)
        .filter_map(|found| span.get(found.range()))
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

/// Removes data heredoc bodies, message flag values and `echo`/`printf` strings.
#[must_use]
pub fn shell_view(cmd: &str) -> String {
    let stripped = blank_comment_quotes(&strip_heredocs(cmd));

    let flagged = replace_with(&FLAGGED, &stripped, true, |found| {
        let flag = group(found, &stripped, 1).unwrap_or("");
        let span = group(found, &stripped, 2).unwrap_or("");

        format!("{flag}{}", blank(span))
    });

    replace_with(&PRINTED, &flagged, true, |found| {
        let all = group_all(found, &flagged);
        let head = group(found, &flagged, 1).unwrap_or("");
        let rest = group(found, &flagged, 2).unwrap_or("");

        // text piped to a shell runs
        if found.group(3).is_some() {
            all.to_owned()
        } else {
            format!(
                "{head}{}",
                replace_with(&QUOTED, rest, true, |quoted| blank(group_all(quoted, rest)))
            )
        }
    })
}

fn group_all<'a>(found: &regress::Match, text: &'a str) -> &'a str {
    text.get(found.range()).unwrap_or("")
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
    replace_with(&QUOTED, view, true, |found| {
        let span = group_all(found, view);
        let inner = sub(span, 1, span.len().saturating_sub(1));
        let first = words(trim(inner)).next().unwrap_or("");

        if !is_match(&HAS_WS, inner)
            || is_match(&ROOTED, first)
            || is_match(&PARENT, first)
            || is_match(&AFTER_REDIRECT, sub(view, 0, found.start()))
        {
            return span.to_owned();
        }

        // a phrase piped into a shell runs
        if is_match(&CODE_PIPE_AFTER, js::from(view, found.end())) {
            return span.to_owned();
        }

        let previous = words(trim_end(sub(view, 0, found.start())))
            .last()
            .unwrap_or("");

        if is_match(&SCRIPT_CARRIER, previous) {
            span.to_owned()
        } else {
            blank(span)
        }
    })
}
