//! The check queue for overbridge, as pure logic over injected samples plus the ticket and estimate
//! files. Covers ticket order, `decide`, the stall watchdog, the estimates and the time limit. The
//! ticket folder and `check-estimates.json` formats are the ones `ob check` reads and writes.

pub mod cgroup;
pub mod command;
pub mod config;
pub mod estimate;
pub mod gate;
mod gpu;
pub mod hold;
pub mod jobserver;
pub mod pass;
#[cfg(test)]
mod pass_lock_tests;
#[cfg(test)]
mod pass_tests;
pub mod predict;
pub mod run;
pub mod sccache;
pub mod scope;
pub mod ticket;
pub mod timeout;
pub mod wake;
pub mod wake_tick;
pub mod watch;
