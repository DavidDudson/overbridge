//! Diff view model for the GUI diff pane: pure data, no rendering and no I/O.
//!
//! [`Layout`] flattens parsed files ([`ob_diff::FileDiff`]) into one row list, split, inline or word diff, with folded hunks
//! collapsed to a header row. Rows hold indices into the files, never text, so building one for a 96k-row
//! diff copies no line. [`word_spans`] marks the changed words of one removed/added pair; [`SpanCache`] computes it
//! only for rows a viewport asks for. [`chunks_of`] cuts the same files into the [`Chunk`]s a local review answers.

mod chunk;
mod layout;
mod viewed;
mod words;

pub use chunk::{
    Chunk, ChunkKind, ChunkNote, SHIP_PROMPT, change_request, chunks_of, flat_line, new_range,
    risk_of,
};
pub use layout::{Extras, Folds, HunkId, Layout, Mode, Row, Shown, ThreadSpot, line_of};
pub use viewed::{Seen, Viewed, seen_of};
pub use words::{
    Change, MAX_LINE_BYTES, Piece, Span, SpanCache, merge_spans, token_spans, word_spans,
};
