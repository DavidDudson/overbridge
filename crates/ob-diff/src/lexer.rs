//! The language-agnostic lexer: per-language patterns, token normalisation and the line-level noise tests
//! (formatting only, imports, comments, moved lines). Conservative: when in doubt a block is signal.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::js::trim;

pub(crate) type Re = &'static LazyLock<Regex>;

/// Per-language lexing rules.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches of the language table, one per rule family"
)]
pub(crate) struct Lang {
    /// A trimmed line that is only a comment.
    pub(crate) comment: Re,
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
    /// C-style block comments, whose continuation lines start with `*`.
    pub(crate) block: bool,
}

#[expect(
    clippy::expect_used,
    reason = "every pattern in this file is a literal checked by the tests that load it"
)]
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("literal pattern compiles")
}

macro_rules! pattern {
    ($name:ident, $src:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($src));
    };
}

pattern!(NEVER, r"a\A");
pattern!(SLASH_COMMENT, r"^(//|/\*|\*/)");
pattern!(HASH_COMMENT, r"^#");
pattern!(DOUBLE_SLASH, r"^//");
pattern!(
    JS_IMPORTS,
    r#"(?m)^\s*(?:import\s+(?:type\s+)?(?:[^;'"]*?\sfrom\s*)?['"][^'"]+['"]|export\s+(?:type\s+)?(?:\*|\{[^}]*\})(?:\s+as\s+[A-Za-z0-9_]+)?\s+from\s*['"][^'"]+['"]|(?:const|let|var)\s+[^=;]+=\s*require\(\s*['"][^'"]+['"]\s*\))\s*;?\s*$"#
);
pattern!(
    JS_OPENER,
    r"^(?:import|export)\s+(?:type\s+)?(?:[A-Za-z0-9_$]+\s*,\s*)?\{$"
);
pattern!(
    PY_IMPORTS,
    r"(?m)^\s*(?:from\s+[A-Za-z0-9_.]+\s+import\s+(?:\([^)]*\)|[^\n(]+)|import\s+[^\n]+)\s*$"
);
pattern!(PY_OPENER, r"^from\s+\S+\s+import\s*\($");
pattern!(
    RUST_IMPORTS,
    r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?(?:use\s+[^;]+;|extern\s+crate\s+[^;]+;)\s*$"
);
pattern!(
    RUST_OPENER,
    r"^(?:pub(?:\([^)]*\))?\s+)?use\s+[A-Za-z0-9_:]*\{$"
);
pattern!(
    GO_IMPORTS,
    r#"(?m)^\s*import\s*(?:\([^)]*\)|(?:[A-Za-z0-9_.]+\s+)?"[^"]+")\s*$"#
);
pattern!(GO_OPENER, r"^import\s*\($");
pattern!(
    JVM_IMPORTS,
    r"(?m)^\s*(?:import|using|package)\s+[^\n;]+;?\s*$"
);
pattern!(
    C_IMPORTS,
    r#"(?m)^\s*#\s*(?:include|import)\s+[<"][^>"]+[>"]\s*$"#
);

static JS: Lang = Lang {
    comment: &SLASH_COMMENT,
    imports: Some(&JS_IMPORTS),
    opener: Some(&JS_OPENER),
    indent: false,
    quotes: true,
    semicolons: true,
    block: true,
};
static PY: Lang = Lang {
    comment: &HASH_COMMENT,
    imports: Some(&PY_IMPORTS),
    opener: Some(&PY_OPENER),
    indent: true,
    quotes: true,
    semicolons: false,
    block: false,
};
static RUST: Lang = Lang {
    comment: &DOUBLE_SLASH,
    imports: Some(&RUST_IMPORTS),
    opener: Some(&RUST_OPENER),
    indent: false,
    quotes: false,
    semicolons: false,
    block: false,
};
static GO: Lang = Lang {
    comment: &DOUBLE_SLASH,
    imports: Some(&GO_IMPORTS),
    opener: Some(&GO_OPENER),
    indent: false,
    quotes: false,
    semicolons: false,
    block: false,
};
static JVM: Lang = Lang {
    comment: &SLASH_COMMENT,
    imports: Some(&JVM_IMPORTS),
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    block: true,
};
static C_LANG: Lang = Lang {
    comment: &SLASH_COMMENT,
    imports: Some(&C_IMPORTS),
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    block: true,
};
static HASH: Lang = Lang {
    comment: &HASH_COMMENT,
    imports: None,
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    block: false,
};
static HASH_INDENT: Lang = Lang {
    comment: &HASH_COMMENT,
    imports: None,
    opener: None,
    indent: true,
    quotes: false,
    semicolons: false,
    block: false,
};
static PLAIN: Lang = Lang {
    comment: &NEVER,
    imports: None,
    opener: None,
    indent: false,
    quotes: false,
    semicolons: false,
    block: false,
};
/// Unknown files: whitespace at the start of a line may matter, nothing is a comment.
static UNKNOWN: Lang = Lang {
    comment: &NEVER,
    imports: None,
    opener: None,
    indent: true,
    quotes: false,
    semicolons: false,
    block: false,
};

pub(crate) fn lang_of(path: &str) -> &'static Lang {
    let ext = path
        .rfind('.')
        .map_or(path, |idx| path.get(idx + 1..).unwrap_or(""))
        .to_lowercase();

    match ext.as_str() {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => &JS,
        "py" => &PY,
        "rs" => &RUST,
        "go" => &GO,
        "java" | "kt" | "kts" | "scala" | "swift" | "dart" | "cs" => &JVM,
        "c" | "h" | "cc" | "cpp" | "hpp" => &C_LANG,
        "sh" | "bash" | "rb" | "nix" | "toml" => &HASH,
        "yml" | "yaml" => &HASH_INDENT,
        "json" | "css" | "scss" => &PLAIN,
        _ => &UNKNOWN,
    }
}

pattern!(GENERATED_MIN, r"\.min\.(js|css)$");
pattern!(GENERATED_EXT, r"\.(pb\.go|generated\.[A-Za-z0-9_]+)$");
pattern!(GENERATED_DIR, r"(^|/)(dist|__generated__)/");

/// Dependency lockfiles by name: package managers that do not end theirs in `.lock`.
const LOCKFILES: [&str; 14] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "bun.lockb",
    "go.sum",
    "gradle.lockfile",
    "packages.lock.json",
    "package.resolved",
    "cabal.project.freeze",
    "pubspec.lock",
    ".terraform.lock.hcl",
    "podfile.lock",
    "deno.lock",
    "mix.lock",
];

fn is_lockfile(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path).to_lowercase();

    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "the name is lowercased above"
    )]
    let lock = base.ends_with(".lock");

    lock || LOCKFILES.contains(&base.as_str())
}

pattern!(
    GENERATED_HEADER,
    r"(?i)@generated|\bDO NOT EDIT\b|\bauto-?generated\b|\bgenerated (?:by|file|code)\b"
);
const HEADER_LINES: usize = 10;

/// An unchanged line in the first lines of a file that says so. A line the diff adds proves nothing: its author could write it.
fn has_generated_header(file: &crate::FileDiff) -> bool {
    file.hunks.iter().any(|hunk| {
        hunk.lines.iter().any(|line| {
            line.kind == crate::LineKind::Context
                && line.no <= HEADER_LINES
                && GENERATED_HEADER.is_match(&line.text)
        })
    })
}

pub(crate) fn is_generated(file: &crate::FileDiff, globs: &[String]) -> bool {
    is_lockfile(&file.path)
        || GENERATED_MIN.is_match(&file.path)
        || GENERATED_EXT.is_match(&file.path)
        || GENERATED_DIR.is_match(&file.path)
        || globs
            .iter()
            .any(|guard| crate::glob::matches(guard, &file.path))
        || has_generated_header(file)
}

pattern!(TEST_DIR, r"(^|/)(__tests__|tests?|specs?|e2e)/");
pattern!(TEST_SUFFIX, r"\.(test|spec|stories)\.[A-Za-z0-9_]+$");
pattern!(TEST_DASH, r"[_-]tests?\.[A-Za-z0-9_]+$");
pattern!(TEST_PY, r"(^|/)test_[^/]+\.py$");
pattern!(TEST_JVM, r"Tests?\.(kt|java|cs|swift)$");

pub(crate) fn is_test_file(path: &str) -> bool {
    [&TEST_DIR, &TEST_SUFFIX, &TEST_DASH, &TEST_PY, &TEST_JVM]
        .iter()
        .any(|re| re.is_match(path))
}

pattern!(
    TOKEN,
    r#""(?:[^"\\]|\\[^\n\r\u{2028}\u{2029}])*"|'(?:[^'\\]|\\[^\n\r\u{2028}\u{2029}])*'|`(?:[^`\\]|\\[^\n\r\u{2028}\u{2029}])*`|[A-Za-z_$][A-Za-z0-9_$]*|[0-9][A-Za-z0-9_.]*|[-+*/%=!<>&|^~?.:]{2,3}|\S"#
);

/// 'x' and "x" are the same token when neither needs an escape.
fn unquote(text: &str, on: bool) -> String {
    if on && text.starts_with('\'') && !text.contains('"') && !text.contains('\\') {
        format!("\"{}\"", crate::js::inner(text))
    } else {
        text.to_owned()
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

fn is_closer(text: &str) -> bool {
    matches!(text, ")" | "]" | "}")
}

/// What a formatter cannot change: tokens without `;`, trailing commas, whitespace and quote style.
pub(crate) fn tokens<Src: AsRef<str>>(lines: &[Src], style: Style) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();

    for line in lines {
        let line = line.as_ref();

        if style.indent && !trim(line).is_empty() {
            all.push(format!("⇥{}", crate::js::indent_of(line)));
        }
        all.extend(
            TOKEN
                .find_iter(line)
                .map(|found| unquote(found.as_str(), style.quotes)),
        );
    }

    let next_real = |from: usize| all.iter().skip(from).find(|text| !text.starts_with('⇥'));

    all.iter()
        .enumerate()
        .filter(|(idx, text)| {
            if text.as_str() == ";" && style.semicolons {
                return false;
            }

            if text.as_str() != "," {
                return true;
            }

            next_real(idx + 1).is_some_and(|next| !is_closer(next))
        })
        .map(|(_, text)| text.clone())
        .collect()
}

pattern!(COMMENT_OPENER, r"//|/\*|#|--");
pattern!(JUMP, r"(?-u:\b)(?:return|throw|break|continue|yield)\s*$");
pattern!(
    CONTINUES,
    r"^\s*(?:[(\[`+\-/*.]|(?:if|while|for|else|do)(?-u:\b))"
);

/// True when only layout changed. Joining lines can change meaning (onto a line comment, after `return`) and
/// `;` is optional only line for line, so a block whose line count changed with either at stake is signal.
pub(crate) fn format_only(removed: &[String], added: &[String], next: &str, lang: &Lang) -> bool {
    let same_lines = removed.len() == added.len();
    let crlf = |ls: &[String]| ls.iter().any(|line| line.ends_with('\r'));

    if crlf(removed) != crlf(added) {
        return false;
    }
    let both = || removed.iter().chain(added.iter());

    if !same_lines && both().any(|line| COMMENT_OPENER.is_match(line) || JUMP.is_match(line)) {
        return false;
    }
    let continues = both()
        .map(String::as_str)
        .chain(std::iter::once(next))
        .any(|line| CONTINUES.is_match(line));
    let style = style_of(lang, same_lines && !continues);

    tokens(removed, style) == tokens(added, style)
}

pub(crate) fn non_blank(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|line| !trim(line).is_empty()).collect()
}

pattern!(
    MEMBER,
    r#"^(?:[A-Za-z0-9_$]+(?:\s+as\s+[A-Za-z0-9_$]+)?|type\s+[A-Za-z0-9_$]+|"[^"]+"|[A-Za-z0-9_.]+\s+"[^"]+"),?$"#
);

/// True when every line of a change is an import statement, or a member inside an import's braces.
pub(crate) fn only_imports(lines: &[String], before: &[String], lang: &Lang) -> bool {
    let real = non_blank(lines);
    let Some(imports) = lang.imports else {
        return false;
    };

    if real.is_empty() {
        return false;
    }
    let joined = real
        .iter()
        .map(|text| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    if trim(&imports.replace_all(&joined, "")).is_empty() {
        return true;
    }

    lang.opener.is_some()
        && real.iter().all(|line| MEMBER.is_match(trim(line)))
        && inside_import_braces(before, lang)
}

/// True when the lines before sit inside an import's braces: members back to an opener.
fn inside_import_braces(before: &[String], lang: &Lang) -> bool {
    let Some(opener) = lang.opener else {
        return false;
    };

    for line in before.iter().rev() {
        let text = trim(line);

        if opener.is_match(text) {
            return true;
        }

        if !MEMBER.is_match(text) {
            return false;
        }
    }

    false
}

/// The byte offset at which each line starts in the lines joined with newlines.
fn line_starts(lines: &[String]) -> Vec<usize> {
    let mut at = 0;

    lines
        .iter()
        .map(|line| {
            let start = at;
            at += line.len() + 1;

            start
        })
        .collect()
}

/// Indexes of the lines that are import statements (or members inside an import's braces, given `before`).
pub(crate) fn import_lines(lines: &[String], before: &[String], lang: &Lang) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let Some(imports) = lang.imports else {
        return found;
    };
    let starts = line_starts(lines);
    let mut row = 0;

    for matched in imports.find_iter(&lines.join("\n")) {
        while starts
            .get(row + 1)
            .is_some_and(|text| *text <= matched.start())
        {
            row += 1;
        }
        // the pattern may match a blank prefix; start at the first non-blank row of the match
        let rows: Vec<&str> = matched.as_str().split('\n').collect();
        let first = rows.iter().position(|rule| !trim(rule).is_empty());

        if let Some(first) = first {
            found.extend(
                rows.iter()
                    .enumerate()
                    .skip(first)
                    .filter(|(_, rule)| !trim(rule).is_empty())
                    .map(|(name, _)| row + name),
            );
        }
    }

    if lang.opener.is_some() && inside_import_braces(before, lang) {
        found.extend(
            lines
                .iter()
                .take_while(|line| MEMBER.is_match(trim(line)))
                .enumerate()
                .map(|(idx, _)| idx),
        );
    }

    found
}

/// Rows covered by import statements, for `outline`: every row of each match, counted from the row the match starts in.
pub(crate) fn import_rows(lines: &[String], lang: &Lang) -> BTreeSet<usize> {
    let mut imported = BTreeSet::new();
    let Some(imports) = lang.imports else {
        return imported;
    };
    let starts = line_starts(lines);
    let mut row = 0;

    for found in imports.find_iter(&lines.join("\n")) {
        while starts
            .get(row + 1)
            .is_some_and(|text| *text <= found.start())
        {
            row += 1;
        }
        imported.extend(row..row + found.as_str().split('\n').count());
    }

    imported
}

/// The tokens of one line, joined: the key two lines share when only layout separates them.
pub(crate) fn line_key(line: &str, lang: &Lang) -> String {
    tokens(&[line], style_of(lang, true)).join(" ")
}

pattern!(STAR_LINE, r"^\*(\s|$)");
pattern!(
    DIRECTIVE,
    r"^(?:#!|//\s*(?:go:|#|@ts-|eslint|prettier|nolint|nosec|biome|istanbul)|/\*\s*(?:eslint|prettier|istanbul|webpack)|#\s*(?:type:|noqa|pragma|nosec|shellcheck|pylint|pyright|mypy|fmt:|isort:))"
);
pattern!(BLOCK_COMMENT, r"/\*[^\n\r\u{2028}\u{2029}]*?\*/");

pub(crate) fn is_star_line(text: &str) -> bool {
    STAR_LINE.is_match(text)
}

pub(crate) fn is_directive(text: &str) -> bool {
    DIRECTIVE.is_match(text)
}

/// True when the line is nothing but comment: no code after a closing star-slash or before an opener.
fn comment_only(line: &str, lang: &Lang) -> bool {
    let mut text = trim(line).to_owned();

    if DIRECTIVE.is_match(&text) {
        return false;
    }

    if lang.block {
        if let Some(rest) = text.strip_prefix("*/") {
            text = trim(rest).to_owned();
        }
        text = trim(&BLOCK_COMMENT.replace_all(&text, " ")).to_owned();

        if let Some(open) = text.find("/*") {
            text = trim(text.get(..open).unwrap_or("")).to_owned();
        }
    }

    text.is_empty()
        || (lang.comment.is_match(&text) && !text.starts_with("/*") && !text.starts_with("*/"))
}

/// True when `before` leaves a block comment open.
fn in_block_comment(before: &[String]) -> bool {
    let mut open = false;

    for line in before {
        let (arg, right) = (line.rfind("/*"), line.rfind("*/"));

        match (arg, right) {
            (Some(arg), Some(right)) if arg > right => open = true,
            (Some(_), None) => open = true,
            (Some(arg), Some(right)) if right > arg => open = false,
            (None, Some(_)) => open = false,
            _ => {}
        }
    }

    open
}

/// True when every line is a comment and each `/*` closes inside the block; `*` lines count only inside a comment.
pub(crate) fn only_comments(real: &[&String], before: &[String], lang: &Lang) -> bool {
    if real.is_empty() {
        return false;
    }
    let opens = real.iter().filter(|line| line.contains("/*")).count();
    let closes = real.iter().filter(|line| line.contains("*/")).count();

    if lang.block && opens != closes {
        return false;
    }
    let star_ok = lang.block
        && (in_block_comment(before) || real.iter().any(|line| trim(line).starts_with("/*")));

    real.iter().all(|line| {
        let text = trim(line);

        (star_ok && STAR_LINE.is_match(text) && !DIRECTIVE.is_match(text))
            || (lang.comment.is_match(text) && comment_only(line, lang))
    })
}

/// A `[A-Za-z0-9_$]` character: what the rules treat as part of a word.
pub(crate) const fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}
