//! Process reads and attribution: `/proc` on Linux, `ps` on macOS, and pure planners over injected samples.

mod channel;
pub mod collate;
pub mod io;
pub mod model;
pub mod parse;
pub mod ps;
pub mod read;
pub mod subagents;
pub mod tree;
pub mod usage;
mod who;

pub use channel::next_major;
pub use model::{EnvProc, GroupProc, GroupSample, Proc, ProcInfo};
pub use read::{ProcCache, ProcFs, Procs};
pub use who::under_agent;
