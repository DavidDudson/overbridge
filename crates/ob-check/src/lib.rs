//! `ob check`: the Rust port of `overbridge check` (`src/commands.ts` `check`, `src/check-queue.ts` `runCheck`, `src/shell.ts`).

pub mod args;
pub mod flow;
pub mod queue;
pub mod record;

mod args_error;
mod assertions;
mod changed;
mod flow_git;
mod flow_heavy;
mod flow_view;
mod graph;
mod shell_cmd;
mod worklist_facts;

pub use flow::{Exit, run};
pub use shell_cmd::{run_explore_shell, run_shell};
