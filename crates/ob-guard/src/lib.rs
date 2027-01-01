//! The `PreToolUse` guard: it decides the path and tool rules for a call, for Claude.

mod bash;
pub mod capacity;
pub mod config;
pub mod decide;
pub mod deny;
pub mod gh_direct;
pub mod gh_nudge;
pub mod gh_write;
mod ln;
pub mod local_dirs;
pub mod log_reads;
pub mod native;
pub mod orchestrator;
pub mod paths;
mod private;
pub use ob_private::gate::recorded;
mod refusals;
pub mod review_posts;
pub mod rm_allow;
mod rules;
pub mod scope;
mod shared_git;
pub mod ship_ask;
mod stack_gate;
mod stack_rebase;
mod suggest;
pub mod tools;
pub mod unanswered;

pub use tools::{Ctx, GhNudge, NativeMode, Setting, Verdict, check};
