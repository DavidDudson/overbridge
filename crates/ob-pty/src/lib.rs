//! Agent session host: the PTY half of `obd`'s session lifecycle, and the supervisor protocol.
//!
//! The host stays dumb: it runs a [`Spawn`] built by the server. Agent state (working, needs input, finished)
//! comes from hooks; nothing here writes state files.

pub mod backend;
pub mod daemon;
pub mod error;
pub mod holder;
pub mod host;
pub mod modes;
pub mod policy;
mod quiet;
pub mod real;
pub mod scrollback;
pub mod serve;
pub mod session;
pub mod settings;
pub mod spec;
pub mod supervise;

pub use backend::{Backend, Control, ExitInfo, Signal, Spawned, Waiter};
pub use error::Failure;
pub use host::{
    Host, SOCKET_NAME, SessionInfo, agent_id, belongs_to, orchestration_id, propose_id,
};
pub use modes::Modes;
pub use ob_frame as frame;
pub use real::NativePty;
pub use scrollback::Scrollback;
pub use session::{Attachment, Event, Session};
pub use spec::{Size, Spawn};
