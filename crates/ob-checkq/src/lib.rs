//! The check queue for overbridge, as pure logic over injected samples plus the ticket and estimate files.
//! Ticket order, `decide`, the stall watchdog, estimates and time limits, and the wake tick's rules. The ticket folder
//! and `check-estimates.json` are also read by the TypeScript panes in `src/queue-read.ts` and `src/check-estimate.ts`.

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
pub mod wake_tick;
pub mod watch;
