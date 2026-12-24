//! What the PR list refreshes share, free of any HTTP client or async runtime.

mod ci;
mod coderabbit;
mod gates;
mod hints;
mod notif;
mod reply;

pub use ci::{CheckFact, CheckOutcome, ci_ignoring_rabbit, is_rabbit_check};
pub use coderabbit::{
    CodeRabbitState, DEFAULT_PENDING, RabbitCheck, RabbitComment, RabbitReview, RabbitSignals,
    classify,
};
pub use gates::{gate_row, gate_rows};
pub use hints::{HINT_MAX_AGE_MS, drop_hints, hints_path, take_hints};
pub use notif::{
    DEFAULT_POLL_SECONDS, MAX_POLL_SECONDS, NOTIFS_PER_PAGE, NotifAnswer, NotifState, NotifVerdict,
    is_quiet, judge_notifs, notif_request, notif_state_path, read_notif_state, watched_keys,
    write_notif_state,
};
pub use reply::RestReply;
