//! The core of the LSP system: how overbridge talks to one language server child.
//!
//! Three parts, none of which knows about obd or the hook. `frame` is the `Content-Length` framing of JSON-RPC over a byte
//! stream (pure). `ready` folds server notifications into a readiness state, so a query before the index is built is
//! answered "not ready" instead of with a fast, partial list. `client` owns the child process and is the only part that does
//! I/O. The design is in `docs/lsp-system.md`.

mod client;
pub mod config;
mod frame;
pub mod host;
pub mod policy;
pub mod watch;
mod ready;

pub use client::{Client, ClientError, Report, file_uri};
pub use frame::{Decoder, FrameError, encode};
pub use ready::{Readiness, Tracker};
