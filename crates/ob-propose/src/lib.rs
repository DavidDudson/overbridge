//! The human approval gate for rules, docs, markdown and comment changes.
//!
//! An agent submits unified diffs; the structured result says what to commit.

mod apply;
mod classify;
mod cmd;
mod model;
mod outcome;
mod review;
mod store;

pub use apply::{ApplyMode, apply_diff, repo_root};
pub use classify::{Kind, ParsedPatch, PatchError, PatchLine, classify, code_refusal, parse_patch};
pub use cmd::{Env, Quote, ROUTES, Reply, reply, run};
pub use model::{
    Batch, ChangeProposal, ChangedNote, CommitDir, Decision, ModelError, NewProposal, NewReply,
    Outcome, ReplyTarget, Status, add, add_reply, decide, result_of, revise, rewrite_reply,
};
pub use review::{Clock, ReviewError, Reviewed, review, review_title, show_review};
pub use store::{UpdateError, lock_decisions, read_batch, update_batch};
