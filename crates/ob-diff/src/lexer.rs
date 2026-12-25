//! The language-agnostic lexer: per-language patterns, token normalisation and line-level noise tests (formatting,
//! imports, comments, moved lines). When in doubt a block is signal.

use ob_glob::{Paths, before_word_ext};
use regex::Regex;
use std::collections::BTreeSet;

use crate::js::trim;
use crate::patterns::Patterns;

pub(crate) type Re = fn(&Patterns) -> &Regex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Comments {
    Line,
    Block,
}

pub(crate) struct Lang {
    /// A trimmed line that is only a comment.
    pub(crate) comment: fn(&str) -> bool,
    /// Import statements; the lines of a change that match nothing else are not imports.
    pub(crate) imports: Option<Re>,
    /// The line before a member list inside a multi-line import.
    pub(crate) opener: Option<Re>,
    /// Leading indentation is meaning here, so it stays in the comparison.
    pub(crate) indent: bool,
    /// 'x' and "x" are the same string.
    pub(crate) quotes: bool,
    /// A trailing `;` is optional.
    pub(crate) semicolons: bool,
    pub(crate) comments: Comments,
}

impl Lang {
    pub(crate) const fn block(&self) -> bool {
        matches!(self.comments, Comments::Block)
    }

    pub(crate) fn imports<'p>(&self, pred: &'p Patterns) -> Option<&'p Regex> {
        self.imports.map(|func| func(pred))
    }

    pub(crate) fn opener<'p>(&self, pred: &'p Patterns) -> Option<&'p Regex> {
        self.opener.map(|func| func(pred))
    }
}

fn slash_comment(line: &str) -> bool {
    ["//", "/*", "*/"].iter().any(|mark| line.starts_with(mark))
}

fn hash_comment(line: &str) -> bool {
    line.starts_with('#')
}

fn double_slash(line: &str) -> bool {
    line.starts_with("//")
}

const fn no_comment(_line: &str) -> bool {
    false
}

static JS: Lang = Lang {
    comment: slash_comment,
    imports: Some(|pred| &pred.js_imports),
    opener: Some(|pred| &pred.js_opener),
    indent: false,
    quotes: true,
    semicolons: true,
    comments: Comments::Block,
};
static PY: Lang = Lang {
    comment: hash_comment,
    imports: Some(|pred| &pred.py_imports),
    opener: Some(|pred| &pred.py_opener),
    indent: true,
    quotes: true,
    semicolons: false,
    comments: Comments::Line,
};
static RUST: Lang = Lang {
    comment: double_slash,
    imports: Some(|pred| &pred.rust_imports),
    opener: Some(|pred| &pred.rust_opener),
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};
static GO: Lang = Lang {
    comment: double_slash,
    imports: Some(|pred| &pred.go_imports),
    opener: Some(|pred| &pred.go_opener),
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};
static JVM: Lang = Lang {
    comment: slash_comment,
    imports: Some(|pred| &pred.jvm_imports),
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Block,
};
static CONFIG: Lang = Lang {
    comment: slash_comment,
    imports: Some(|pred| &pred.c_imports),
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Block,
};
static HASH: Lang = Lang {
    comment: hash_comment,
    imports: None,
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};
static HASH_INDENT: Lang = Lang {
    comment: hash_comment,
    imports: None,
    opener: None,
    indent: true,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};
static PLAIN: Lang = Lang {
    comment: no_comment,
    imports: None,
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};
/// Unknown files: whitespace at the start of a line may matter, nothing is a comment.
static UNKNOWN: Lang = Lang {
    comment: no_comment,
    imports: None,
    opener: None,
    indent: true,
    quotes: false,
    semicolons: false,
    comments: Comments::Line,
};

pub(crate) fn lang_of(path: &str) -> &'static Lang {
    let ext = path
        .rfind('.')
        .map_or(path, |idx| path.get(idx.saturating_add(1)..).unwrap_or(""))
        .to_lowercase();

    match ext.as_str() {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => &JS,
        "py" => &PY,
        "rs" => &RUST,
        "go" => &GO,
        "java" | "kt" | "kts" | "scala" | "swift" | "dart" | "cs" => &JVM,
        "c" | "h" | "cc" | "cpp" | "hpp" => &CONFIG,
        "sh" | "bash" | "rb" | "nix" | "toml" => &HASH,
        "yml" | "yaml" => &HASH_INDENT,
        "json" | "css" | "scss" => &PLAIN,
        _ => &UNKNOWN,
    }
}

const HEADER_LINES: usize = 10;

/// An unchanged line in the first lines of a file that says so. A line the diff adds proves nothing: its author could write it.
fn has_generated_header(pred: &Patterns, file: &crate::FileDiff) -> bool {
    file.hunks.iter().any(|handle| {
        handle.lines.iter().any(|left| {
            left.kind == crate::LineKind::Context
                && left.no <= HEADER_LINES
                && pred.generated_header.is_match(&left.text)
        })
    })
}

pub(crate) fn is_generated(pred: &Patterns, file: &crate::FileDiff, config: &Paths) -> bool {
    pred.lockfiles.is_match(&file.path)
        || pred.generated.is_match(&file.path)
        || before_word_ext(&file.path).is_some_and(|stem| pred.generated_stem.is_match(stem))
        || config.is_match(&file.path)
        || has_generated_header(pred, file)
}

pub(crate) fn is_test_file(pred: &Patterns, path: &str) -> bool {
    pred.test_path.is_match(path)
        || before_word_ext(path).is_some_and(|stem| pred.test_stem.is_match(stem))
}

/// 'x' and "x" are the same token when neither needs an escape.
fn unquote(ticket: &str, on: bool) -> String {
    if on && ticket.starts_with('\'') && !ticket.contains('"') && !ticket.contains('\\') {
        format!("\"{}\"", crate::js::inner(ticket))
    } else {
        ticket.to_owned()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Style {
    indent: bool,
    quotes: bool,
    semicolons: bool,
}

pub(crate) const fn style_of(lang: &Lang, semicolons: bool) -> Style {
    Style {
        indent: lang.indent,
        quotes: lang.quotes,
        semicolons: semicolons && lang.semicolons,
    }
}

fn is_closer(ticket: &str) -> bool {
    matches!(ticket, ")" | "]" | "}")
}

/// What a formatter cannot change: tokens without `;`, trailing commas, whitespace and quote style.
pub(crate) fn tokens<State: AsRef<str>>(
    pred: &Patterns,
    lines: &[State],
    style: Style,
) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();

    for line in lines {
        let line = line.as_ref();

        if style.indent && !trim(line).is_empty() {
            all.push(format!("⇥{}", crate::js::indent_of(line)));
        }
        all.extend(
            pred.token
                .find_iter(line)
                .map(|msg| unquote(msg.as_str(), style.quotes)),
        );
    }

    let next_real = |from: usize| {
        all.iter()
            .skip(from)
            .find(|ticket| !ticket.starts_with('⇥'))
    };

    all.iter()
        .enumerate()
        .filter(|(idx, ticket)| {
            if ticket.as_str() == ";" && style.semicolons {
                return false;
            }

            if ticket.as_str() != "," {
                return true;
            }

            next_real(idx.saturating_add(1)).is_some_and(|next| !is_closer(next))
        })
        .map(|(_, ticket)| ticket.clone())
        .collect()
}

fn opens_comment(line: &str) -> bool {
    ["//", "/*", "#", "--"]
        .iter()
        .any(|mark| line.contains(mark))
}

/// True when only layout changed.
///
/// Joining lines can change meaning (onto a line comment, after `return`) and `;` is optional only line for line, so a
/// block whose line count changed with either at stake is signal.
pub(crate) fn format_only(
    pred: &Patterns,
    removed: &[String],
    added: &[String],
    next: &str,
    lang: &Lang,
) -> bool {
    let same_lines = removed.len() == added.len();
    let crlf = |ls: &[String]| ls.iter().any(|left| left.ends_with('\r'));

    if crlf(removed) != crlf(added) {
        return false;
    }
    let both = || removed.iter().chain(added.iter());

    if !same_lines && both().any(|left| opens_comment(left) || pred.jump.is_match(left)) {
        return false;
    }
    let continues = both()
        .map(String::as_str)
        .chain(std::iter::once(next))
        .any(|left| pred.continues.is_match(left));
    let style = style_of(lang, same_lines && !continues);

    tokens(pred, removed, style) == tokens(pred, added, style)
}

pub(crate) fn non_blank(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|left| !trim(left).is_empty()).collect()
}

pub(crate) fn only_imports(
    pred: &Patterns,
    lines: &[String],
    before: &[String],
    lang: &Lang,
) -> bool {
    let real = non_blank(lines);
    let Some(imports) = lang.imports(pred) else {
        return false;
    };

    if real.is_empty() {
        return false;
    }
    let joined = real
        .iter()
        .map(|state| state.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    if trim(&imports.replace_all(&joined, "")).is_empty() {
        return true;
    }

    lang.opener.is_some()
        && real.iter().all(|left| pred.member.is_match(trim(left)))
        && inside_import_braces(pred, before, lang)
}

/// Members run back to an opener.
fn inside_import_braces(pred: &Patterns, before: &[String], lang: &Lang) -> bool {
    let Some(opener) = lang.opener(pred) else {
        return false;
    };

    for line in before.iter().rev() {
        let ticket = trim(line);

        if opener.is_match(ticket) {
            return true;
        }

        if !pred.member.is_match(ticket) {
            return false;
        }
    }

    false
}

/// Offsets into the lines joined with newlines.
fn line_starts(lines: &[String]) -> Vec<usize> {
    let mut at = 0_usize;

    lines
        .iter()
        .map(|left| {
            let start = at;
            at = at.saturating_add(left.len()).saturating_add(1);

            start
        })
        .collect()
}

pub(crate) fn import_lines(
    pred: &Patterns,
    lines: &[String],
    before: &[String],
    lang: &Lang,
) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let Some(imports) = lang.imports(pred) else {
        return found;
    };
    let starts = line_starts(lines);
    let mut row = 0_usize;

    for msg in imports.find_iter(&lines.join("\n")) {
        while starts
            .get(row.saturating_add(1))
            .is_some_and(|state| *state <= msg.start())
        {
            row = row.saturating_add(1);
        }
        // the pattern may match a blank prefix; start at the first non-blank row of the match
        let rows: Vec<&str> = msg.as_str().split('\n').collect();
        let first = rows.iter().position(|result| !trim(result).is_empty());

        if let Some(first) = first {
            found.extend(
                rows.iter()
                    .enumerate()
                    .skip(first)
                    .filter(|(_, result)| !trim(result).is_empty())
                    .map(|(num, _)| row.saturating_add(num)),
            );
        }
    }

    if lang.opener.is_some() && inside_import_braces(pred, before, lang) {
        found.extend(
            lines
                .iter()
                .take_while(|left| pred.member.is_match(trim(left)))
                .enumerate()
                .map(|(idx, _)| idx),
        );
    }

    found
}

/// Rows covered by import statements, for `outline`: every row of each match, counted from the row the match starts in.
pub(crate) fn import_rows(pred: &Patterns, lines: &[String], lang: &Lang) -> BTreeSet<usize> {
    let mut imported = BTreeSet::new();
    let Some(imports) = lang.imports(pred) else {
        return imported;
    };
    let starts = line_starts(lines);
    let mut row = 0_usize;

    for msg in imports.find_iter(&lines.join("\n")) {
        while starts
            .get(row.saturating_add(1))
            .is_some_and(|state| *state <= msg.start())
        {
            row = row.saturating_add(1);
        }
        imported.extend(row..row.saturating_add(msg.as_str().split('\n').count()));
    }

    imported
}

/// Two lines share this key when only layout separates them.
pub(crate) fn line_key(pred: &Patterns, line: &str, lang: &Lang) -> String {
    tokens(pred, &[line], style_of(lang, true)).join(" ")
}

pub(crate) fn is_star_line(ticket: &str) -> bool {
    ticket
        .strip_prefix('*')
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

pub(crate) fn is_directive(pred: &Patterns, ticket: &str) -> bool {
    pred.directive.is_match(ticket)
}

fn comment_only(pred: &Patterns, line: &str, lang: &Lang) -> bool {
    let mut ticket = trim(line).to_owned();

    if pred.directive.is_match(&ticket) {
        return false;
    }

    if lang.block() {
        if let Some(rest) = ticket.strip_prefix("*/") {
            ticket = trim(rest).to_owned();
        }
        ticket = trim(&pred.block_comment.replace_all(&ticket, " ")).to_owned();

        if let Some(open) = ticket.find("/*") {
            ticket = trim(ticket.get(..open).unwrap_or("")).to_owned();
        }
    }

    ticket.is_empty()
        || ((lang.comment)(&ticket) && !ticket.starts_with("/*") && !ticket.starts_with("*/"))
}

fn in_block_comment(before: &[String]) -> bool {
    before
        .iter()
        .fold(false, |open, line| open_after(line, open))
}

fn open_after(line: &str, mut open: bool) -> bool {
    let mut rest = line;

    while let Some(first) = rest.chars().next() {
        let mut skip = first.len_utf8();

        if open {
            if rest.starts_with("*/") {
                open = false;
                skip = 2;
            }
        } else if rest.starts_with("//") {
            break;
        } else if rest.starts_with("/*") {
            open = true;
            skip = 2;
        } else if rest.starts_with("*/") {
            skip = 2;
        } else if matches!(first, '"' | '\'' | '`') {
            skip = quoted_len(rest, first).unwrap_or(skip);
        }
        rest = rest.get(skip..).unwrap_or("");
    }

    open
}

fn quoted_len(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;

    for (at, ch) in text.char_indices().skip(1) {
        if !escaped && ch == quote {
            return Some(at.saturating_add(1));
        }
        escaped = !escaped && ch == '\\';
    }

    None
}

/// True when every line is a comment and each `/*` closes inside the block; `*` lines count only inside a comment.
pub(crate) fn only_comments(
    pred: &Patterns,
    real: &[&String],
    before: &[String],
    lang: &Lang,
) -> bool {
    if real.is_empty() {
        return false;
    }
    let opens = real.iter().filter(|left| left.contains("/*")).count();
    let closes = real.iter().filter(|left| left.contains("*/")).count();

    if lang.block() && opens != closes {
        return false;
    }
    let star_ok = lang.block()
        && (in_block_comment(before) || real.iter().any(|left| trim(left).starts_with("/*")));

    real.iter().all(|left| {
        let ticket = trim(left);

        (star_ok && is_star_line(ticket) && !pred.directive.is_match(ticket))
            || ((lang.comment)(ticket) && comment_only(pred, left, lang))
    })
}

/// A `[A-Za-z0-9_$]` character: what the rules treat as part of a word.
pub(crate) const fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}
#[cfg(test)]
mod path_tests {
    use super::is_test_file;
    use crate::patterns::patterns;

    #[test]
    fn a_test_path_is_named_or_placed_as_one() {
        let cases = [
            ("tests/a.rs", true),
            ("a/__tests__/b.js", true),
            ("e2e/a", true),
            ("a/spec/b/c.rb", true),
            ("a_spec.rb", true),
            ("spec/a.py", false),
            ("tests", false),
            ("a.test.ts", true),
            ("a.stories.tsx", true),
            ("a.test.ts.map", false),
            ("a.test.t-s", false),
            ("a_test.go", true),
            ("a-tests.ts", true),
            ("atest.go", false),
            ("a/test_b.py", true),
            ("test_.py", false),
            ("FooTest.java", true),
            ("FooTests.cs", true),
            ("Foo.java", false),
        ];

        for (path, want) in cases {
            assert_eq!(
                is_test_file(patterns().expect("patterns"), path),
                want,
                "{path}"
            );
        }
    }
}

#[cfg(test)]
mod generated_tests {
    use crate::patterns::patterns;

    #[test]
    fn a_lockfile_or_build_output_is_generated() {
        let cases = [
            ("yarn.lock", true),
            ("a/Cargo.LOCK", true),
            (".lock", false),
            ("a/Package-Lock.json", true),
            (".terraform.lock.hcl", true),
            ("dist/a.js", true),
            ("a/__generated__/b", true),
            ("dist", false),
            ("a.min.js", true),
            ("a.MIN.js", false),
            ("a.pb.go", true),
            ("a.generated.ts", true),
            ("a.generated.ts.map", false),
            ("a.generated", false),
        ];

        for (path, want) in cases {
            assert_eq!(
                {
                    let pred = patterns().expect("patterns");

                    pred.lockfiles.is_match(path)
                        || pred.generated.is_match(path)
                        || ob_glob::before_word_ext(path)
                            .is_some_and(|stem| pred.generated_stem.is_match(stem))
                },
                want,
                "{path}"
            );
        }
    }
}
