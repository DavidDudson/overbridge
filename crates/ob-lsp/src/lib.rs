//! The core of the LSP system: how overbridge talks to one language server child, knowing nothing of obd or the hook.
//!
//! `frame` is the pure JSON-RPC framing; `ready` folds server notifications into a readiness state, so a query before
//! the index is built answers "not ready" instead of a fast partial list; `client` owns the child and is the only I/O.
mod client;
pub mod config;
mod frame;
pub mod host;
pub mod policy;
mod ready;
pub mod watch;

pub use client::{Client, ClientError, Report, file_uri};
pub use frame::{Decoder, FrameError, encode};
pub use ready::{Readiness, Tracker};
