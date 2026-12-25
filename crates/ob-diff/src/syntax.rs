//! Lexes one side of a hunk into classified tokens; each language is a data row in [`syntax_of`].
//!
//! It never guesses: a side it cannot lex to a clean end has no tokens, and the line rules judge it alone.

use crate::types::{Token, TokenKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feature {
    BlockComments,
    /// Ordinary quoted strings may span lines.
    MultilineStrings,
    /// A line comment starts only at the start of a line or after a space (`${#x}` in shell).
    SpacedComment,
    /// A quote inside a word is part of the word (`it's` in YAML).
    BareQuotes,
    /// `'a` is a lifetime unless it closes as a character, and `r#"…"#` is a raw string.
    RustLiterals,
    /// `/…/` is a literal where an operand may start.
    RegexLiterals,
    /// Indentation carries meaning, so it is a token of its own.
    Indent,
    /// `<<` may open a body the scanner does not follow.
    Heredocs,
    /// A line ending in `|` or `>` opens a body the scanner does not follow.
    BlockScalars,
}

use Feature::{
    BareQuotes, BlockComments, BlockScalars, Heredocs, Indent, MultilineStrings, RegexLiterals,
    RustLiterals, SpacedComment,
};

#[derive(Clone, Copy)]
pub(crate) struct Syntax {
    keywords: &'static [&'static str],
    line_comment: &'static [&'static str],
    /// Characters that open and close a string.
    quotes: &'static str,
    /// Delimiters of strings that may span lines.
    long: &'static [&'static str],
    features: &'static [Feature],
}

impl Syntax {
    pub(crate) fn has(self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }
}

const PLAIN: Syntax = Syntax {
    keywords: &["true", "false", "null"],
    line_comment: &[],
    quotes: "\"",
    long: &[],
    features: &[],
};

const C_LIKE: Syntax = Syntax {
    line_comment: &["//"],
    quotes: "\"'",
    features: &[BlockComments],
    ..PLAIN
};

const HASH: Syntax = Syntax {
    line_comment: &["#"],
    quotes: "\"'",
    features: &[SpacedComment],
    ..PLAIN
};

const JS: Syntax = Syntax {
    keywords: &[
        "abstract",
        "any",
        "as",
        "async",
        "await",
        "boolean",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "namespace",
        "new",
        "null",
        "number",
        "of",
        "override",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "static",
        "string",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "typeof",
        "undefined",
        "var",
        "void",
        "while",
        "yield",
    ],
    long: &["`"],
    features: &[BlockComments, RegexLiterals],
    ..C_LIKE
};

const RUST: Syntax = Syntax {
    keywords: &[
        "Self", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
        "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
        "move", "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while",
    ],
    features: &[BlockComments, MultilineStrings, RustLiterals],
    ..C_LIKE
};

const GO: Syntax = Syntax {
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "false",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "nil",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "true",
        "type",
        "var",
    ],
    long: &["`"],
    ..C_LIKE
};

const JVM: Syntax = Syntax {
    keywords: &[
        "abstract",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "data",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "false",
        "final",
        "finally",
        "for",
        "fun",
        "if",
        "implements",
        "import",
        "in",
        "interface",
        "internal",
        "is",
        "let",
        "new",
        "null",
        "object",
        "open",
        "override",
        "package",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "sealed",
        "static",
        "super",
        "suspend",
        "switch",
        "this",
        "throw",
        "throws",
        "true",
        "try",
        "val",
        "var",
        "void",
        "when",
        "while",
        "yield",
    ],
    long: &["\"\"\""],
    ..C_LIKE
};

const CPP: Syntax = Syntax {
    keywords: &[
        "auto",
        "bool",
        "break",
        "case",
        "char",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "double",
        "else",
        "enum",
        "extern",
        "false",
        "float",
        "for",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "namespace",
        "new",
        "nullptr",
        "private",
        "protected",
        "public",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "struct",
        "switch",
        "template",
        "this",
        "throw",
        "true",
        "typedef",
        "union",
        "unsigned",
        "virtual",
        "void",
        "volatile",
        "while",
    ],
    ..C_LIKE
};

const PYTHON: Syntax = Syntax {
    keywords: &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "self", "try", "while", "with", "yield",
    ],
    long: &["\"\"\"", "'''"],
    features: &[Indent],
    ..HASH
};

const SHELL: Syntax = Syntax {
    keywords: &[
        "case", "do", "done", "elif", "else", "esac", "false", "fi", "for", "function", "if", "in",
        "return", "then", "true", "until", "while",
    ],
    features: &[SpacedComment, MultilineStrings, Heredocs],
    ..HASH
};

const RUBY: Syntax = Syntax {
    keywords: &[
        "begin", "class", "def", "do", "else", "elsif", "end", "ensure", "false", "for", "if",
        "module", "nil", "rescue", "return", "self", "super", "then", "true", "unless", "until",
        "when", "while", "yield",
    ],
    features: &[SpacedComment, MultilineStrings, Heredocs],
    ..HASH
};

const NIX: Syntax = Syntax {
    keywords: &[
        "assert", "else", "false", "if", "in", "inherit", "let", "null", "rec", "then", "true",
        "with",
    ],
    quotes: "\"",
    long: &["''"],
    features: &[SpacedComment, BlockComments, MultilineStrings],
    ..HASH
};

const TOML: Syntax = Syntax {
    long: &["\"\"\"", "'''"],
    ..HASH
};

const YAML: Syntax = Syntax {
    features: &[SpacedComment, BareQuotes, Indent, BlockScalars],
    ..HASH
};

const CSS: Syntax = Syntax {
    quotes: "\"'",
    features: &[BlockComments],
    ..PLAIN
};

pub(crate) fn syntax_of(path: &str) -> Option<Syntax> {
    let ext = path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase())?;

    Some(match ext.as_str() {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => JS,
        "rs" => RUST,
        "go" => GO,
        "java" | "kt" | "kts" | "scala" | "swift" | "dart" | "cs" => JVM,
        "c" | "h" | "cc" | "cpp" | "hpp" => CPP,
        "py" => PYTHON,
        "sh" | "bash" => SHELL,
        "rb" => RUBY,
        "nix" => NIX,
        "toml" => TOML,
        "yml" | "yaml" => YAML,
        "json" => PLAIN,
        "css" => CSS,
        "scss" => C_LIKE,
        _ => return None,
    })
}

#[derive(Clone, PartialEq, Eq)]
enum Open {
    Code,
    Comment,
    /// A string waiting for this closer.
    Str(String),
}

struct Scanner<'a> {
    syntax: Syntax,
    rest: &'a str,
    before: Option<char>,
    open: Open,
    out: Vec<Token>,
    held: String,
}

fn token(kind: TokenKind, text: &str) -> Token {
    Token {
        text: text.to_owned(),
        kind,
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn closing(text: &str, closer: &str) -> Option<usize> {
    let mut escaped = false;

    for (at, ch) in text.char_indices() {
        if !escaped && text.get(at..).is_some_and(|tail| tail.starts_with(closer)) {
            return Some(at.saturating_add(closer.len()));
        }
        escaped = !escaped && ch == '\\' && !closer.starts_with("\"#");
    }

    None
}

fn regex_len(text: &str) -> Option<usize> {
    let mut escaped = false;
    let mut class = false;

    for (at, ch) in text.char_indices().skip(1) {
        if !escaped && !class && ch == '/' {
            return Some(at.saturating_add(1));
        }
        class = (class || (!escaped && ch == '[')) && (escaped || ch != ']');
        escaped = !escaped && ch == '\\';
    }

    None
}

impl<'a> Scanner<'a> {
    fn advance(&mut self, len: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at_checked(len).unwrap_or((self.rest, ""));
        self.before = taken.chars().next_back().or(self.before);
        self.rest = rest;

        taken
    }

    fn emit(&mut self, kind: TokenKind, len: usize) {
        let taken = self.advance(len);
        // the spaces inside a string are part of its value
        let text = if kind == TokenKind::String {
            taken
        } else {
            taken.trim()
        };

        if !text.is_empty() {
            self.out.push(token(kind, text));
        }
    }

    fn hold(&mut self, len: usize) {
        self.held
            .push_str(self.rest.get(..len).unwrap_or(self.rest));
    }

    fn resume(&mut self) {
        let (kind, end) = match &self.open {
            Open::Code => return,
            Open::Comment => (
                TokenKind::Comment,
                self.rest.find("*/").map(|at| at.saturating_add(2)),
            ),
            Open::Str(closer) => (TokenKind::String, closing(self.rest, closer)),
        };

        if end.is_some() {
            self.open = Open::Code;
        }
        let len = end.unwrap_or(self.rest.len());

        if kind == TokenKind::String {
            self.hold(len);
        }
        self.emit(kind, len);
    }

    fn comment(&mut self) -> bool {
        if self.syntax.has(BlockComments) && self.rest.starts_with("/*") {
            let end = self.rest.get(2..).and_then(|tail| tail.find("*/"));

            if end.is_none() {
                self.open = Open::Comment;
            }
            let len = end.map_or(self.rest.len(), |at| at.saturating_add(4));
            self.emit(TokenKind::Comment, len);

            return true;
        }
        let spaced = !self.syntax.has(SpacedComment) || self.before.is_none_or(char::is_whitespace);
        let in_url = self.before == Some(':')
            || matches!(self.out.as_slice(), [.., name, open] if name.text == "url" && open.text == "(");
        let line = spaced
            && !in_url
            && self
                .syntax
                .line_comment
                .iter()
                .any(|mark| self.rest.starts_with(mark));

        if line {
            self.emit(TokenKind::Comment, self.rest.len());
        }

        line
    }

    /// `false` when the string must close on this line and does not.
    fn string(&mut self, skip: usize, closer: &str, spans: bool) -> bool {
        let end = self
            .rest
            .get(skip..)
            .and_then(|body| closing(body, closer))
            .map(|len| len.saturating_add(skip));

        if end.is_none() {
            if !spans {
                return false;
            }
            self.open = Open::Str(closer.to_owned());
            self.hold(self.rest.len());
        }
        self.emit(TokenKind::String, end.unwrap_or(self.rest.len()));

        true
    }

    /// A raw string opening here: its opener's length and its closer.
    fn raw_string(&self) -> Option<(usize, String)> {
        if !self.syntax.has(RustLiterals) || self.before.is_some_and(is_word) {
            return None;
        }
        let body = self.rest.strip_prefix('b').unwrap_or(self.rest);
        let body = body.strip_prefix('r')?;
        let hashes = body
            .len()
            .saturating_sub(body.trim_start_matches('#').len());
        body.get(hashes..)?.strip_prefix('"')?;
        let skip = self.rest.find('"')?.saturating_add(1);

        Some((skip, format!("\"{}", "#".repeat(hashes))))
    }

    /// `None` when no string opens here, `Some(false)` when it cannot be lexed.
    fn quoted(&mut self, first: char) -> Option<bool> {
        if let Some(mark) = self
            .syntax
            .long
            .iter()
            .find(|mark| self.rest.starts_with(*mark))
        {
            return Some(self.string(mark.len(), mark, true));
        }

        if let Some((skip, closer)) = self.raw_string() {
            return Some(self.string(skip, &closer, true));
        }
        let inside_word = self.syntax.has(BareQuotes) && self.before.is_some_and(is_word);

        if !self.syntax.quotes.contains(first) || inside_word {
            return None;
        }
        let mut chars = self.rest.chars().skip(1);
        let lifetime = self.syntax.has(RustLiterals)
            && first == '\''
            && chars.next() != Some('\\')
            && chars.next() != Some('\'');

        if lifetime {
            return None;
        }

        Some(self.string(
            1,
            first.encode_utf8(&mut [0; 4]),
            self.syntax.has(MultilineStrings),
        ))
    }

    /// When true, a `/` here opens a regular expression and does not divide.
    fn operand_may_start(&self) -> bool {
        self.out.last().is_none_or(|last| match last.kind {
            TokenKind::Delimiter => !matches!(last.text.as_str(), ")" | "]" | "}" | "<"),
            TokenKind::Keyword => true,
            TokenKind::Normal | TokenKind::String | TokenKind::Comment => false,
        })
    }

    fn word(&mut self) {
        let len = self
            .rest
            .find(|ch: char| !is_word(ch))
            .unwrap_or(self.rest.len());
        let text = self.advance(len);
        let kind = if self.syntax.keywords.contains(&text) {
            TokenKind::Keyword
        } else {
            TokenKind::Normal
        };
        self.out.push(token(kind, text));
    }

    /// `false` when the line cannot be lexed.
    fn step(&mut self) -> bool {
        let Some(first) = self.rest.chars().next() else {
            return true;
        };

        if first.is_whitespace() {
            self.advance(first.len_utf8());

            return true;
        }

        if self.comment() {
            return true;
        }

        // a closer with no opener: the hunk starts somewhere this scanner cannot see
        if self.syntax.has(BlockComments) && self.rest.starts_with("*/") {
            return false;
        }

        if let Some(lexed) = self.quoted(first) {
            return lexed;
        }

        if self.syntax.has(RegexLiterals)
            && first == '/'
            && self.operand_may_start()
            && let Some(len) = regex_len(self.rest)
        {
            self.emit(TokenKind::String, len);
        } else if is_word(first) {
            self.word();
        } else {
            self.emit(TokenKind::Delimiter, first.len_utf8());
        }

        true
    }

    fn line(&mut self, line: &'a str) -> Option<Vec<Token>> {
        self.rest = line;
        self.before = None;
        self.resume();

        while !self.rest.is_empty() {
            if !self.step() {
                return None;
            }
        }

        Some(std::mem::take(&mut self.out))
    }
}

/// Whether the side starts part way through a block comment: its first line is a `*` continuation and a
/// closer comes before any opener.
fn starts_in_comment(syntax: Syntax, lines: &[&str]) -> bool {
    let closes_first = lines
        .iter()
        .find_map(|line| match (line.find("/*"), line.find("*/")) {
            (None, None) => None,
            (opener, closer) => Some(closer.is_some_and(|at| opener.is_none_or(|open| at < open))),
        })
        .unwrap_or(false);

    syntax.has(BlockComments)
        && closes_first
        && lines
            .iter()
            .map(|line| line.trim())
            .find(|line| !line.is_empty())
            .and_then(|line| line.strip_prefix('*'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '/']))
}

impl Scanner<'_> {
    fn new(syntax: Syntax, lines: &[&str]) -> Self {
        Self {
            syntax,
            rest: "",
            before: None,
            open: if starts_in_comment(syntax, lines) {
                Open::Comment
            } else {
                Open::Code
            },
            out: Vec::new(),
            held: String::new(),
        }
    }
}

/// `None` when a comment or string is left open at the end.
pub(crate) fn lex(syntax: Syntax, lines: &[&str]) -> Option<Vec<Vec<Token>>> {
    let mut scanner = Scanner::new(syntax, lines);
    let tokens = lines
        .iter()
        .map(|line| scanner.line(line))
        .collect::<Option<Vec<_>>>()?;

    (scanner.open == Open::Code).then_some(tokens)
}

pub(crate) fn spanning_text(syntax: Syntax, lines: &[&str]) -> Vec<String> {
    let mut scanner = Scanner::new(syntax, lines);
    let held = lines
        .iter()
        .map(|line| {
            scanner.line(line);
            scanner.out.clear();

            std::mem::take(&mut scanner.held)
        })
        .collect();

    if matches!(scanner.open, Open::Str(_)) {
        return lines.iter().map(|&line| line.to_owned()).collect();
    }

    held
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{lex, syntax_of};
    use crate::types::TokenKind;

    /// Each line's tokens, a comment marked `#` and a string `$`.
    fn lexed(path: &str, lines: &[&str]) -> Option<String> {
        let tokens = lex(syntax_of(path)?, lines)?;

        Some(
            tokens
                .iter()
                .map(|line| {
                    line.iter()
                        .map(|token| match token.kind {
                            TokenKind::Comment => format!("#[{}]", token.text),
                            TokenKind::String => format!("$[{}]", token.text),
                            TokenKind::Normal | TokenKind::Keyword | TokenKind::Delimiter => {
                                token.text.clone()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join(" / "),
        )
    }

    #[test]
    fn strings_and_comments_are_told_apart_or_the_side_is_refused() {
        let cases: [(&str, &[&str], Option<&str>); 12] = [
            (
                "a.ts",
                &["f('//x'); // y"],
                Some("f ( $['//x'] ) ; #[// y]"),
            ),
            (
                "a.ts",
                &["s.replace(/'/g, q)"],
                Some("s . replace ( $[/'/] g , q )"),
            ),
            ("a.ts", &["a /* b", "c */ d"], Some("a #[/* b] / #[c */] d")),
            (
                "a.ts",
                &[" * more", " */", "x"],
                Some("#[* more] / #[*/] / x"),
            ),
            ("a.ts", &["x", "*/"], None),
            ("a.ts", &["a /* open"], None),
            ("a.ts", &["'unclosed"], None),
            (
                "a.rs",
                &["fn f<'a>(c: char) { '\"' }"],
                Some("fn f < ' a > ( c : char ) { $['\"'] }"),
            ),
            (
                "a.rs",
                &["r#\"a \" // b\"#;"],
                Some("$[r#\"a \" // b\"#] ;"),
            ),
            ("a.sh", &["echo ${#x} # n"], Some("echo $ { # x } #[# n]")),
            ("a.yml", &["a: it's # n"], Some("a : it ' s #[# n]")),
            ("a.py", &["\"\"\"doc"], None),
        ];

        for (path, lines, want) in cases {
            assert_eq!(lexed(path, lines).as_deref(), want, "{path} {lines:?}");
        }
    }

    #[test]
    fn an_unknown_extension_has_no_grammar() {
        assert_eq!(lexed("a.txt", &["x"]), None);
    }
}
