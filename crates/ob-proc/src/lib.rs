//! Process reads and attribution: `/proc` on Linux, `ps` on macOS, and pure planners over injected samples.

pub mod collate;
#[cfg(target_os = "linux")]
pub mod connector;
pub mod darwin;
pub mod gpu;
pub mod io;
pub mod model;
pub mod old_panes;
pub mod parse;
pub mod ps;
pub mod read;
pub mod subagents;
pub mod tree;
pub mod usage;
mod who;

pub use model::{EnvProc, GroupProc, GroupSample, Proc, ProcInfo};
pub use ob_channel::next_major;
pub use read::{ProcCache, ProcFs, Procs};
pub use who::under_agent;
