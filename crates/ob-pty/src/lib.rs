//! Agent session host: the PTY half of `obd`'s session lifecycle, and the supervisor protocol it takes over from
//! `src/agent-supervisor.ts`, `src/agent-restart.ts` and `src/orchestration-keep.ts`.
//!
//! The host is deliberately dumb: it runs a [`Spawn`] (`{argv, env, cwd}`, built by the server) in a pseudo-terminal,
//! keeps a capped scrollback, lets clients attach and detach, and reports the exit. Agent state (working, needs input,
//! finished) keeps coming from hooks; nothing here writes state files.

pub mod backend;
pub mod daemon;
pub mod error;
pub mod holder;
pub mod host;
pub mod modes;
pub mod policy;
pub mod real;
pub mod scrollback;
pub mod serve;
pub mod session;
pub mod settings;
pub mod spec;
pub mod supervise;

pub use backend::{Backend, Control, ExitInfo, Signal, Spawned, Waiter};
pub use error::Failure;
pub use host::{Host, SOCKET_NAME, SessionInfo, agent_id, belongs_to, propose_id};
pub use modes::Modes;
pub use ob_frame as frame;
pub use real::NativePty;
pub use scrollback::Scrollback;
pub use session::{Attachment, Event, Session};
pub use spec::{Size, Spawn};
