//! Process reads and attribution for overbridge.
//!
//! a `/proc` reader on Linux, `ps` on macOS, and pure planners over injected samples (`tree`: which workspace a process belongs
//! to, `usage`: the usage view's groups).

pub mod collate;
pub mod model;
pub mod parse;
pub mod ps;
pub mod read;
pub mod subagents;
pub mod tree;
pub mod usage;
mod who;

pub use model::{EnvProc, GroupProc, Proc, ProcInfo};
pub use read::{ProcCache, ProcFs, Procs};
pub use who::under_agent;
