//! Focused diff: unified diff text in, analysis, mini diff out. A port of `src/focused-diff.ts` and
//! `src/focused-rules.ts`: pure, deterministic and conservative (a block that cannot be proven noise is shown).
//! The lexer is language-agnostic, so parsing never fails. The syntax-aware differ (`difft --display json`)
//! stays an external call: its findings arrive here as [`FileFacts`].

mod analyze;
mod error;
mod glob;
mod js;
mod lexer;
mod parse;
mod patterns;
mod render;
mod rules;
mod stats;
mod types;

pub use analyze::analyze;
pub use error::DiffError;
pub use parse::parse_diff;
pub use render::{
    MAX_WHOLE_FILE_LINES, SideRow, SideText, focused_diff, import_target, render_focused,
    show_file, side_rows,
};
pub use rules::{
    is_docs_file, is_ident, is_mirror_file, modifiers_only, normalize_key,
    rename_pairs, threaded_key,
};
pub use stats::{HiddenStats, Stats, focused_stats, render_stats, stats_of};
pub use types::{
    AnalyzedFile, AnalyzedHunk, Change, DiffLine, FileDiff, FileFacts, FileStatus, FocusOptions,
    Hunk, LineKind, Noise, Part, Token, TokenSet, changes, count_changed_lines,
};
