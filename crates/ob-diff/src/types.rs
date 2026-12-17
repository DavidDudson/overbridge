//! The data the focused diff passes between its steps.

use std::collections::{HashMap, HashSet};
use std::fmt;

/// Why a block or file is not worth reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Noise {
    Format,
    Imports,
    Moved,
    Comments,
    Generated,
    Renamed,
    Mode,
    /// A new test or story file: listed with its size, its lines are not shown.
    Tests,
    /// The same edit, line for line, as a file shown above: listed, not repeated.
    Repeated,
    /// Documentation files (markdown, text): listed, not shown. Files that instruct an agent are not documentation.
    Docs,
    /// One name changed to another, the same way at three or more places, and the old name gone from every added line.
    Identifiers,
    /// The same token run added to (or removed from) three or more lines: the first is shown, the rest are hidden.
    Threaded,
    /// Only `export`, `readonly`, `declare` or `override` added or removed.
    Modifiers,
    /// A schema or example file restating a setting that another changed file in the diff names.
    Mirrors,
}

impl Noise {
    pub const ALL: [Self; 14] = [
        Self::Format,
        Self::Imports,
        Self::Moved,
        Self::Comments,
        Self::Generated,
        Self::Renamed,
        Self::Mode,
        Self::Tests,
        Self::Repeated,
        Self::Docs,
        Self::Identifiers,
        Self::Threaded,
        Self::Modifiers,
        Self::Mirrors,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Format => "format",
            Self::Imports => "imports",
            Self::Moved => "moved",
            Self::Comments => "comments",
            Self::Generated => "generated",
            Self::Renamed => "renamed",
            Self::Mode => "mode",
            Self::Tests => "tests",
            Self::Repeated => "repeated",
            Self::Docs => "docs",
            Self::Identifiers => "identifiers",
            Self::Threaded => "threaded",
            Self::Modifiers => "modifiers",
            Self::Mirrors => "mirrors",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|name| name.as_str() == text)
    }
}

impl fmt::Display for Noise {
    fn fmt(&self, file: &mut fmt::Formatter<'_>) -> fmt::Result {
        file.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
    /// 1-based line number: in the old file for removed lines, in the new file for added and context lines.
    pub no: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl FileStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    pub old_path: String,
    pub status: FileStatus,
    pub similarity: Option<i64>,
    pub mode_change: bool,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

/// One changed token as the syntax-aware differ reports it: its text and grammar class
/// (`normal`, `keyword`, `string`, `comment`, `type`, `delimiter`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub kind: String,
}

/// What the difftastic tokens say changed in a block, for the cross-block kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenSet {
    pub removed: Vec<Token>,
    pub added: Vec<Token>,
    pub paired: bool,
}

/// A run of removed and added lines; `noise` is set when it is not worth reading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub removed: Vec<String>,
    pub added: Vec<String>,
    pub noise: Option<Noise>,
    /// A noise block that `hide_imports` removes from every view without a trace: no marker, no count in the summary.
    pub silent: bool,
    pub tokens: Option<TokenSet>,
    /// A short detail for the marker (`count→total`).
    pub note: Option<String>,
    /// Lines the syntax-aware differ says only changed in layout, left out of `removed` and `added`; 0 when none.
    pub layout: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Unchanged lines between change blocks.
    Context(Vec<String>),
    Change(Change),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzedHunk {
    pub header: String,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzedFile {
    pub path: String,
    pub old_path: String,
    pub status: FileStatus,
    pub similarity: Option<i64>,
    pub mode_change: bool,
    pub binary: bool,
    /// Set when the whole file is noise.
    pub noise: Option<Noise>,
    /// On a file hidden as repeated: the file whose identical change is shown.
    pub same_as: Option<String>,
    /// On the file that shows a change: the other files that carry the same one.
    pub repeats: Vec<String>,
    pub hunks: Vec<AnalyzedHunk>,
}

/// The change blocks of a file, in order.
pub fn changes(file: &AnalyzedFile) -> impl Iterator<Item = &Change> {
    file.hunks
        .iter()
        .flat_map(|hunk| hunk.parts.iter())
        .filter_map(|path| match path {
            Part::Change(ch) => Some(ch),
            Part::Context(_) => None,
        })
}

/// Added and removed line totals of some blocks.
pub fn count_changed_lines<'a>(cs: impl IntoIterator<Item = &'a Change>) -> (usize, usize) {
    cs.into_iter().fold((0, 0), |(arg, rule), ch| {
        (
            arg.saturating_add(ch.added.len()),
            rule.saturating_add(ch.removed.len()),
        )
    })
}

/// What a syntax-aware differ (difftastic) says about one file.
///
/// It holds the 1-based lines it reports as changed on each side,
/// and, of those, the lines where every changed token is a comment. A line it does not report only changed in layout.
#[derive(Debug, Clone, Default)]
pub struct FileFacts {
    pub old_changed: HashSet<usize>,
    pub new_changed: HashSet<usize>,
    pub old_comment: HashSet<usize>,
    pub new_comment: HashSet<usize>,
    /// The changed tokens on each reported line, in order: what the cross-block kinds read.
    pub old_tokens: Option<HashMap<usize, Vec<Token>>>,
    pub new_tokens: Option<HashMap<usize, Vec<Token>>>,
}

#[derive(Debug, Clone, Default)]
pub struct FocusOptions {
    /// Noise kinds to show anyway.
    pub keep: HashSet<Noise>,
    /// Per new path, what the syntax-aware differ found; a file with no entry is judged by the lexer alone.
    pub facts: HashMap<String, FileFacts>,
    /// Globs of generated files (repo config): their changes collapse to one line.
    pub generated: Vec<String>,
    /// Added or deleted files print this many lines, then a count (default 20).
    pub max_whole_file_lines: Option<usize>,
    /// Unchanged lines kept either side of a change (default 2).
    pub context: Option<usize>,
    /// Hide every import change without a trace: whole import blocks, and import lines inside a block that also changes code.
    pub hide_imports: bool,
}
