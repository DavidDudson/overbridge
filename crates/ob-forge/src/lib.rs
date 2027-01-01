//! Forge-neutral types: what engine crates read of a pull request, issue, check or review, naming no client.

mod checks;
mod ci;
mod context;
mod error;
mod failed;
mod item;
mod light;
mod listen_hint;
mod next;
mod port;
mod prlist;
mod review;
mod status;
mod stored;
mod wire;

pub use checks::{CheckBucket, CheckRow, FailClass, RunIds};
pub use ci::{
    CiRuns, Fetched, Hint, LogError, LogReply, ReadLog, Section, render_hinted, render_sections,
};
pub use context::{
    CONTEXT_VERSION, ConflictFacts, ContextCheck, ContextComment, ContextFailed, ContextOk,
    ContextReply, ContextReview, ContextReviewer, ContextThread, FailingCheck, LogTarget,
    PrContext,
};
pub use error::ForgeError;
pub use failed::{DEFAULT_TAIL, MAX_JOBS, Shown, render_failed, show_log};
pub use item::{ClosedBy, ForgeItem, ItemComment, ItemKind, ItemRef};
pub use light::LightError;
pub use listen_hint::strip_listen_hint;
pub use next::{RERUN_BUDGET, next_of, status_of};
pub use port::{
    BareOf, CheckReport, ClaimedPr, ContextRead, Forge, ForgeHost, LightItems, LocalContext,
    MentionScan, SearchText,
};
pub use prlist::{PrListCache, PrListKind, REVIEW_PAGE_SIZE};
pub use review::{Found, Graphql, LineComment, PendingNote, PendingReview};
pub use status::{
    NextAction, PrStatus, StatusBase, StatusChecks, StatusFacts, StatusFailed, StatusGate,
    StatusNext, StatusReview, StatusReviews, StatusThread, StatusThreads, WatchState,
};
pub use stored::{bundle_file, context_dir, list_stored, read_stored, write_stored};
pub use wire::{ApiOut, ApiRead, GhReply, GhRequest, ItemRead, Need, Source, parse_reply};
