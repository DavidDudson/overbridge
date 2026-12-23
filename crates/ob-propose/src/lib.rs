//! `overbridge propose`: the human approval gate for rules, docs, markdown and comment changes. An agent submits each change as a
//! unified diff; the user steps through them and the agent gets a structured result saying what to commit.

mod apply;
mod classify;
mod cmd;
mod model;
mod review;
mod store;

pub use apply::{ApplyMode, apply_diff, repo_root};
pub use classify::{Kind, ParsedPatch, PatchError, PatchLine, classify, code_refusal, parse_patch};
pub use cmd::{Env, ROUTES, Reply, run};
pub use model::{
    Batch, ChangeProposal, ChangedNote, CommitDir, Decision, ModelError, NewProposal, Outcome,
    Status, add, decide, result_of, revise,
};
pub use review::{Clock, ReviewError, Reviewed, review, review_title, show_review, type_into};
pub use store::{UpdateError, lock_decisions, read_batch, update_batch};
