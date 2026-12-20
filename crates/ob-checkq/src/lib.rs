//! The check queue for overbridge, as pure logic over injected samples plus the ticket and estimate files.
//! Ports `src/check-queue.ts` (ticket order, `decide`, the stall watchdog), `src/check-estimate.ts` and
//! `src/check-timeout.ts`. The ticket folder and `check-estimates.json` formats are unchanged, so a TypeScript
//! `overbridge check` and a Rust one share one queue. Process supervision and the `ob check` client are not here yet.

pub mod command;
pub mod config;
pub mod estimate;
pub mod gate;
pub mod hold;
mod num;
pub mod pass;
#[cfg(test)]
mod pass_lock_tests;
#[cfg(test)]
mod pass_tests;
pub mod run;
pub mod scope;
pub mod ticket;
pub mod timeout;
pub mod wake;
pub mod wake_rules;
pub mod watch;
