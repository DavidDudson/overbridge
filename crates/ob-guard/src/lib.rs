//! The `PreToolUse` guard in Rust: it decides the path and tool rules for a call, for Claude and for agy.
//!
//! Layout: [`paths`] (symlink-resolving containment, as `src/paths.ts`), [`config`] (the `guard-config.json` cache and
//! `ob-config` behind it), [`tools`] (the rules), [`deny`] (the config's `deny` patterns) and [`scope`] (the workspace the
//! call runs in).

mod bash;
pub mod config;
pub mod decide;
pub mod deny;
mod error;
pub mod gh_nudge;
pub mod native;
pub mod orchestrator;
pub mod paths;
mod refusals;
pub mod rm_allow;
mod rules;
pub mod scope;
pub mod ship_ask;
mod suggest;
pub mod tools;

pub use error::{LoadError, RmRefusal};
pub use tools::{Agent, Ctx, GhNudge, NativeMode, Setting, Verdict, check};
