//! What the guard's text rules should read of a shell command: the command with the text that is only data taken out.
//! Port of `src/shell-view.ts`; the doc comments there explain each rule.

use std::sync::LazyLock;

use regress::Regex;

use crate::js::{self, group, is_match, re, replace_with, sub, trim, trim_end, words};

/// Words whose heredoc body runs as commands, so it stays visible.
const CODE_RECEIVERS: [&str; 11] = [
    "sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "eval", "source", ".",
];

/// A pipe into a stage that runs what it reads, so text piped there is code. Source text, to be embedded in larger patterns.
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
static CD: LazyLock<Regex> =
    LazyLock::new(|| re(r#"^\s*cd\s+(?:--\s+)?("[^"]*"|'[^']*'|[^\s;&|]+)\s*$"#, ""));
static WRAPPED: LazyLock<Regex> = LazyLock::new(|| re(r#"^(["'])(.*)\1$"#, ""));
static EXPANDS: LazyLock<Regex> = LazyLock::new(|| re(r"[$`*?{}]", ""));
static SCRIPT_CARRIER: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:-[A-Za-z]*c|--run|--command|eval|exec)$", ""));
static ROOTED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:~|/)", ""));
static PARENT: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|/)\.\.(?:/|$)", ""));
static HAS_WS: LazyLock<Regex> = LazyLock::new(|| re(r"\s", ""));

fn basename(w: &str) -> &str {
    w.rfind('/').map_or(w, |i| js::from(w, i + 1))
}

/// `w.replace(/^['"]|['"]$/g, "")`: one leading and one trailing quote.
fn unquote_ends(w: &str) -> &str {
    let w = w.strip_prefix(['\'', '"']).unwrap_or(w);

    w.strip_suffix(['\'', '"']).unwrap_or(w)
}

/// Whether text before a `<<` hands its heredoc to something that executes it. An unclear receiver counts as one, so the body stays visible.
fn receives_code(before: &str, after: &str) -> bool {
    if is_match(&CODE_PIPE, after) {
        return true;
    }

    let last = SPLIT_BEFORE
        .find_iter(before)
        .last()
        .map_or(before, |m| js::from(before, m.end()));
    let mut seen = false;

    for w in words(last) {
        if ASSIGNMENT.find(w).is_some() {
            continue;
        }

        seen = true;

        if CODE_RECEIVERS.contains(&basename(unquote_ends(w))) {
            return true;
        }
    }

    !seen
}

/// Whether `prefix` ends inside an open quote, where a `<<` is text.
fn inside_quote(prefix: &str) -> bool {
    // a command substitution opens a fresh quoting context
    let sub_at = [prefix.rfind("$("), prefix.rfind('`')]
        .into_iter()
        .flatten()
        .max();
    let tail = sub_at.map_or(prefix, |i| js::from(prefix, i + 1));
    let bare = replace_with(&ESCAPE_DOT, tail, true, |_| String::new());

    bare.matches('\'').count() % 2 == 1 || bare.matches('"').count() % 2 == 1
}

/// The line index of the terminator `word` at or after `from`. A `<<-` heredoc ignores leading tabs.
fn terminator_at(lines: &[&str], from: usize, word: &str, tabs: bool) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, l)| (if tabs { l.trim_start_matches('\t') } else { l }) == word)
        .map(|(i, _)| i)
}

fn lines_in<'a>(lines: &'a [&'a str], from: usize, to: usize) -> &'a [&'a str] {
    lines.get(from..to).unwrap_or_default()
}

/// `cmd` with the bodies of heredocs that feed data (`cat`, `python3 -`, `git commit -F -`) removed; the terminator line stays.
pub fn strip_heredocs(cmd: &str) -> String {
    let lines: Vec<&str> = cmd.split('\n').collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;

    while let Some(&line) = lines.get(i) {
        out.push(line);

        let mut next = i + 1;
        let mut stop = false;

        for op in HEREDOC_OP.find_iter(line) {
            let before = sub(line, 0, op.start());
            let earlier = out.get(..out.len() - 1).unwrap_or_default();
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
            next = end + 1;
        }

        if stop {
            out.extend_from_slice(lines.get(i + 1..).unwrap_or_default());

            break;
        }

        i = next;
    }

    out.join("\n")
}

/// A quoted string with its text gone but any command substitution kept, since that runs.
fn blank(span: &str) -> String {
    if span.starts_with('\'') {
        return "''".to_owned();
    }

    let kept: Vec<&str> = SUBSTITUTION
        .find_iter(span)
        .filter_map(|m| span.get(m.range()))
        .collect();

    format!("\"{}\"", kept.join(" "))
}

/// The first message flag (`-m`, `--body`, `--title`...) whose double-quoted value holds a backtick pair, or `None`.
pub fn backticked_data(cmd: &str) -> Option<String> {
    let stripped = strip_heredocs(cmd);

    BACKTICKED.find_iter(&stripped).find_map(|m| {
        let value = group(&m, &stripped, 2)?;
        let bare = replace_with(&ESCAPE, value, true, |_| String::new());

        if is_match(&BACKTICK_PAIR, &bare) {
            group(&m, &stripped, 1).map(str::to_owned)
        } else {
            None
        }
    })
}

/// `cmd` read as the guard's text rules should: heredoc data bodies, message flags' values and `echo`/`printf` strings removed.
pub fn shell_view(cmd: &str) -> String {
    let stripped = strip_heredocs(cmd);

    let flagged = replace_with(&FLAGGED, &stripped, true, |m| {
        let flag = group(m, &stripped, 1).unwrap_or("");
        let span = group(m, &stripped, 2).unwrap_or("");

        format!("{flag}{}", blank(span))
    });

    replace_with(&PRINTED, &flagged, true, |m| {
        let all = group_all(m, &flagged);
        let head = group(m, &flagged, 1).unwrap_or("");
        let rest = group(m, &flagged, 2).unwrap_or("");

        // text piped to a shell runs
        if m.group(3).is_some() {
            all.to_owned()
        } else {
            format!(
                "{head}{}",
                replace_with(&QUOTED, rest, true, |q| blank(group_all(q, rest)))
            )
        }
    })
}

fn group_all<'a>(m: &regress::Match, s: &'a str) -> &'a str {
    s.get(m.range()).unwrap_or("")
}

/// The folder a leading `cd` in one simple command moves to, as written, or `None` for no `cd`, an option-only one or a target that expands.
pub fn cd_target(piece: &str) -> Option<String> {
    let m = CD.find(piece)?;
    let raw = group(&m, piece, 1)?;
    let target = WRAPPED
        .find(raw)
        .and_then(|w| group(&w, raw, 2))
        .unwrap_or(raw);

    if target.is_empty() || target == "-" || is_match(&EXPANDS, target) {
        None
    } else {
        Some(target.to_owned())
    }
}

/// `view` for the path scan only: a quoted phrase (a search pattern, a script, a message) is no path, so it is blanked.
pub fn path_view(view: &str) -> String {
    replace_with(&QUOTED, view, true, |m| {
        let span = group_all(m, view);
        let inner = sub(span, 1, span.len().saturating_sub(1));
        let first = words(trim(inner)).next().unwrap_or("");

        if !is_match(&HAS_WS, inner) || is_match(&ROOTED, first) || is_match(&PARENT, first) {
            return span.to_owned();
        }

        // a phrase piped into a shell runs
        if is_match(&CODE_PIPE_AFTER, js::from(view, m.end())) {
            return span.to_owned();
        }

        let previous = words(trim_end(sub(view, 0, m.start())))
            .last()
            .unwrap_or("");

        if is_match(&SCRIPT_CARRIER, previous) {
            span.to_owned()
        } else {
            blank(span)
        }
    })
}
