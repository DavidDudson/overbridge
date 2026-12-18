//! `ob check`: the Rust port of `overbridge check` (`src/commands.ts` `check`, `src/check-queue.ts` `runCheck`, `src/shell.ts`).

pub mod args;
pub mod flow;
pub mod queue;
pub mod record;

mod error;
mod flow_git;
mod flow_heavy;
mod flow_view;

pub use error::{CaptureError, GrepError};
pub use flow::{Exit, run};
