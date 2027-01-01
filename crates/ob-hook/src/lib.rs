//! The agent hook. `run` records each event `dispatch` routes here and returns the advice the call
//! earns (read, `cd`, REPL-chain and approval nudges, missing-file hint) as a `Reply`.

pub mod agent_gate;
mod approvals;
mod asks;
mod calls;
mod classify;
#[cfg(test)]
mod corpus_tests;
mod cpu;
mod denial;
pub mod dispatch;
mod edits;
mod env;
mod fspath;
mod gh;
pub mod guard;
mod history;
mod hold;
pub mod inbox;
mod lone_poll;
mod lsp_diagnostics;
mod lsp_nudge;
mod lsp_refuse;
mod lsp_rules;
mod missing_path;
mod origin;
pub mod permission_gate;
mod poll_nudge;
mod prompt;
pub mod providers;
mod read_nudge;
mod redact;
pub mod refresh;
mod repl_chain;
mod run;
mod sandbox;
mod schedule;
mod session;
mod state;
mod stop;
mod timing;
mod tooling;
mod turn;
mod unanswered;
mod util;

pub use cpu::{system_cores, system_sample};
pub use env::{BgScope, Env, Nudge};
pub use refresh::spawn as spawn_refresh;
pub use run::{Ports, Reply, run};
pub use session::woken;
pub use stop::background_shells_now as background_shells;
pub use stop::claude_ancestor;
pub use timing::Timer;
