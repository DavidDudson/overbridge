//! The agent hook in Rust: what `recordHook` in `src/agent-hook.ts` does for the tool events, byte for byte.
//!
//! Handled here: `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `Notification`, `PermissionRequest` and
//! `SessionStart`. Every other event (and a failed `Read` of a missing file, whose hint needs the path rules) is handed
//! to the TypeScript hook by `dispatch`. Advice (the nudges) is not written here: nothing installs this binary yet.

mod classify;
mod denial;
pub mod dispatch;
mod edits;
mod env;
mod gh;
mod history;
mod origin;
pub mod refresh;
mod run;
mod state;
mod timing;
mod tooling;
mod turn;
mod util;

pub use env::{Env, KILL_SWITCH};
pub use refresh::spawn as spawn_refresh;
pub use run::{Ports, run};
pub use timing::Timer;
