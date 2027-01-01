//! The tables the diff reads a language by. A language is a [`Language`] its provider registers; no crate here names one.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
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

#[derive(Debug, Clone, Copy)]
pub struct Syntax {
    pub keywords: &'static [&'static str],
    pub line_comment: &'static [&'static str],
    /// Characters that open and close a string.
    pub quotes: &'static str,
    /// Delimiters of strings that may span lines.
    pub long: &'static [&'static str],
    pub features: &'static [Feature],
}

impl Syntax {
    /// Data with literals and no comments, the base of the rest.
    pub const PLAIN: Self = Self {
        keywords: &["true", "false", "null"],
        line_comment: &[],
        quotes: "\"",
        long: &[],
        features: &[],
    };

    pub const C_LIKE: Self = Self {
        line_comment: &["//"],
        quotes: "\"'",
        features: &[Feature::BlockComments],
        ..Self::PLAIN
    };

    pub const HASH: Self = Self {
        line_comment: &["#"],
        quotes: "\"'",
        features: &[Feature::SpacedComment],
        ..Self::PLAIN
    };

    #[must_use]
    pub fn has(self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comments {
    Line,
    Block,
}

/// How a changed line is compared and told from noise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRules {
    /// What a trimmed line that is only a comment starts with.
    pub comment: &'static [&'static str],
    /// Matches import statements; the lines of a change that match nothing else are not imports.
    pub imports: Option<&'static str>,
    /// Matches the line before a member list inside a multi-line import.
    pub opener: Option<&'static str>,
    /// Leading indentation is meaning here, so it stays in the comparison.
    pub indent: bool,
    /// 'x' and "x" are the same string.
    pub quotes: bool,
    /// A trailing `;` is optional.
    pub semicolons: bool,
    pub comments: Comments,
}

impl LineRules {
    pub const SLASH: &'static [&'static str] = &["//", "/*", "*/"];

    /// Nothing is a comment or an import, the base of the rest.
    pub const PLAIN: Self = Self {
        comment: &[],
        imports: None,
        opener: None,
        indent: false,
        quotes: false,
        semicolons: false,
        comments: Comments::Line,
    };

    pub const HASH: Self = Self {
        comment: &["#"],
        ..Self::PLAIN
    };
}

#[derive(Debug, Clone, Copy)]
pub struct Language {
    /// Lower case.
    pub extensions: &'static [&'static str],
    pub lines: &'static LineRules,
    pub syntax: Syntax,
}

/// The languages a binary registers, one list per provider.
#[derive(Debug, Clone, Copy, Default)]
pub struct Languages(&'static [&'static [Language]]);

impl Languages {
    pub const NONE: Self = Self(&[]);

    #[must_use]
    pub const fn new(providers: &'static [&'static [Language]]) -> Self {
        Self(providers)
    }

    pub fn iter(self) -> impl Iterator<Item = &'static Language> {
        self.0.iter().copied().flatten()
    }

    #[must_use]
    pub fn for_extension(self, extension: &str) -> Option<&'static Language> {
        self.iter()
            .find(|language| language.extensions.contains(&extension))
    }
}
