//! Focused diff: unified diff text in, analysis, mini diff out. Pure, deterministic and conservative (a block that cannot be proven noise is shown).
//! Parsing never fails. Where the language is known, each hunk is also lexed into tokens (`syntax`, `facts`), and the
//! kinds that need to know what a word is read those.

mod analyze;
mod comments;
mod error;
mod facts;
mod glob;
mod js;
mod lexer;
mod parse;
mod patterns;
mod render;
mod rules;
mod stats;
mod syntax;
mod types;

pub use analyze::analyze;
pub use comments::without_comment_hunks;
pub use error::DiffError;
pub use parse::parse_diff;
pub use render::{
    MAX_WHOLE_FILE_LINES, SideRow, SideText, focused_diff, import_target, render_focused,
    show_file, side_rows,
};
pub use rules::{
    INSTRUCTIONS_NOTE, is_docs_file, is_ident, is_instruction_file, is_mirror_file, modifiers_only,
    normalize_key, rename_pairs, threaded_key,
};
pub use stats::{HiddenStats, Stats, focused_stats, render_stats, stats_of};
pub use types::{
    AnalyzedFile, AnalyzedHunk, Change, DiffLine, FileDiff, FileStatus, FocusOptions, Hunk,
    LineKind, Noise, Part, Token, TokenKind, TokenSet, changes, count_changed_lines,
};
