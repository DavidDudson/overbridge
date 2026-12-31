//! GUI diff pane state, no toolkit: the renderer behind `Pane` reads `DiffState` and sends it `Move`s.

mod anchor;
mod code_ref;
mod comments;
mod copy;
mod edited;
mod findings;
mod focus;
mod fold;
mod items;
mod list;
mod marks;
mod patch;
mod prefs;
mod review;
mod review_pane;
mod risks;
mod state;
mod threads;
mod trail;
mod viewing;
mod wrap;

pub use code_ref::{CodeRef, CommitRange, Missed};
pub use comments::{Comment, Comments, Side, Typed, locate, type_into};
pub use findings::{Card, CardAct, CardId, Findings};
pub use focus::{FileFocus, reasons, safe_to_skip, why_hidden};
pub use items::item_label;
pub use list::{ListRow, PrHead, RepoSection, head_parts, list_rows, repo_of};
pub use marks::{Mark, gutter, minimap};
pub use ob_action::{FindingSeverity, HeldMark, HunkIndex, SHIP_PROMPT};
pub use ob_diffview::{
    Chunk, ChunkKind, ChunkNote, Highlight, Seen, Viewed, change_request, chunks_of, flat_line,
    risk_of, seen_of,
};
pub use patch::{PatchAction, PatchRefusal, hunk_patch};
pub use prefs::{DiffPrefs, Signatures};
pub use review::{Outbound, ReviewList, ThawError, notes_in};
pub use review_pane::{BodyLine, ChunkView, Effect, LineKind, ListLine, ReviewPane, ReviewView};
pub use risks::Risks;
pub use state::{DiffState, Move, PrLines};
pub use threads::{Thread, Threads, pending_only};
pub use trail::Trail;
pub use wrap::{Columns, TAB_COLUMNS, finding_text, line_breaks, line_count, risk_text, why_text};
