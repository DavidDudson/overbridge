//! The agent hook in Rust: what `recordHook` in `src/agent-hook.ts` does for the tool events, byte for byte.
//!
//! Handled here: `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Notification`, `PermissionRequest` and
//! `SessionStart`. Every other event is handed to the TypeScript hook by `dispatch`. The advice a call earns (the read, `cd`,
//! REPL-chain and approval nudges, and the hint for a missing file) is returned by `run` as a `Reply`.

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
mod lsp_diagnostics;
mod lsp_nudge;
mod lsp_refuse;
mod lsp_rules;
mod missing_path;
mod origin;
pub mod permission_gate;
mod poll_nudge;
mod prompt;
mod read_nudge;
mod redact;
pub mod refresh;
mod repl_chain;
mod run;
mod sandbox;
mod session;
mod state;
mod stop;
mod timing;
mod tooling;
mod turn;
mod util;

pub use cpu::{system_cores, system_sample};
pub use env::{BgScope, Env, Nudge};
pub use refresh::spawn as spawn_refresh;
pub use run::{Ports, Reply, run};
pub use stop::background_shells_now as background_shells;
pub use stop::{claude_ancestor, running};
pub use timing::Timer;
