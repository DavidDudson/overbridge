//! Agent session host: the PTY half of `obd`'s session lifecycle, and the supervisor protocol it takes over from
//! `src/agent-supervisor.ts`, `src/agent-restart.ts` and `src/orchestration-keep.ts`.
//!
//! The host is deliberately dumb: it runs a [`SpawnSpec`] (`{argv, env, cwd}`, built by the server) in a pseudo-terminal,
//! keeps a capped scrollback, lets clients attach and detach, and reports the exit. Agent state (working, needs input,
//! finished) keeps coming from hooks; nothing here writes state files.

pub mod backend;
pub mod error;
pub mod host;
pub mod policy;
pub mod real;
pub mod scrollback;
pub mod session;
pub mod spec;
pub mod supervise;

pub use backend::{Control, ExitInfo, PtyBackend, Signal, Spawned, Waiter};
pub use error::PtyError;
pub use host::{Host, SessionInfo};
pub use real::NativePty;
pub use scrollback::Scrollback;
pub use session::{Attachment, Event, Session};
pub use spec::{Size, SpawnSpec};
