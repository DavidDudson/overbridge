//! The `PreToolUse` guard in Rust, in shadow: it decides the path and tool rules of `src/guard.ts` for a call, and the
//! shadow run compares its answer with the TypeScript guard's, which stays the one that decides.
//!
//! Layout: [`paths`] (symlink-resolving containment, as `src/paths.ts`), [`config`] (the `guard-config.json` cache and
//! `ob-config` behind it), [`tools`] (the rules), [`deny`] (the config's `deny` patterns) and [`shadow`] (the comparison and
//! its mismatch records).

mod bash;
pub mod config;
pub mod decide;
pub mod deny;
pub mod gh_nudge;
pub mod native;
pub mod orchestrator;
pub mod paths;
mod refusals;
pub mod rm_allow;
mod rules;
pub mod shadow;
pub mod ship_ask;
mod suggest;
pub mod tools;

pub use tools::{Agent, Ctx, GhNudge, NativeMode, Verdict, check};
