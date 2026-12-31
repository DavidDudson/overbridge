//! What the PR list refreshes share, free of any HTTP client or async runtime.
//!
//! A gate pattern is handed back as text: the caller compiles it with the regex engine whose matching it must equal
//! (`regress` for JavaScript, `regex` where an engine's difference is accepted).

mod ci;
mod coderabbit;
mod gates;
mod hints;
mod jobs;
mod linked;
mod lists;
mod notif;
mod parent;
mod refs;
mod reply;
mod reuse;
mod reviewers;
mod stage;

pub use ci::{CheckFact, CheckOutcome, ci_ignoring_rabbit, is_rabbit_check};
pub use coderabbit::{
    CodeRabbitState, DEFAULT_PENDING, RabbitCheck, RabbitComment, RabbitReview, RabbitSignals,
    classify, short_duration,
};
pub use gates::{gate_row, gate_rows};
pub use hints::{HINT_MAX_AGE_MS, drop_hints, hints_path, take_hints};
pub use jobs::{JobState, job_counts};
pub use linked::{ChecksOf, Lookup};
pub use lists::Lists;
pub use notif::{
    DEFAULT_POLL_SECONDS, MAX_POLL_SECONDS, NOTIFS_PER_PAGE, NotifAnswer, NotifState, NotifVerdict,
    is_quiet, judge_notifs, notif_request, notif_state_path, read_notif_state, write_notif_state,
};
pub use parent::merged_parent;
pub use refs::insert_refs;
pub use reply::RestReply;
pub use reuse::{Listed, Reuse, split_reuse};
pub use reviewers::{
    Author, Bot, Check, Comment, Request, Review, ReviewerView, Status, Thread, Threads,
    Unresolved, count_threads, reviewer_statuses,
};
pub use stage::{PrAction, Stage, StageFacts, actions_of, stage_of};
