//! State of the GUI diff pane (#1077): what a window shows and where the cursor is, with no toolkit in it. The
//! renderer behind the `Pane` trait reads `DiffState` and sends it `Move`s; the tests need no window.

mod anchor;
mod comments;
mod copy;
mod findings;
mod focus;
mod list;
mod marks;
mod patch;
mod review;
mod review_pane;
mod state;

pub use comments::{Comment, Comments, Side, locate};
pub use findings::Findings;
pub use focus::{FileFocus, reasons};
pub use list::{ListRow, RepoSection, list_rows, repo_of};
pub use marks::{Mark, gutter, minimap};
pub use ob_action::{HeldMark, Tier};
pub use patch::{PatchAction, hunk_patch};
pub use review::{
    Chunk, ChunkKind, ChunkNote, Outbound, ReviewList, SHIP_PROMPT, ThawError, change_request,
    chunks_of, notes_in, risk_of,
};
pub use review_pane::{BodyLine, ChunkView, Effect, LineKind, ListLine, ReviewPane, ReviewView};
pub use state::{DiffState, Move};
