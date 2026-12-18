//! What the PR list refreshes share, free of any HTTP client or async runtime, so the native CLI, the daemon and the GitHub client
//! all use one copy: the webhook hints (`src/watch-hints.ts`), the CI gates applied to rows (`src/ci-gate.ts`; `ob_config::gate_lookup` finds a repo's patterns) and the
//! notification probe's judge and state (`src/notif-probe.ts`). A gate pattern is handed back as text: the caller compiles it with
//! the regex engine whose matching it must equal (`regress` for JavaScript, `regex` where an engine's difference is accepted).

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
