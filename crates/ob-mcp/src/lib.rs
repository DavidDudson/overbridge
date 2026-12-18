//! The overbridge MCP stdio server in Rust: the same tool list, schemas, per-caller scope, error text, long-reply spill and
//! session marker as `src/mcp.ts`, so a client cannot tell the two apart. Each call still runs the CLI as a child.
//!
//! The tool table is `proto/mcp-tools.json`, frozen from the removed `src/native-tools.ts` and edited by hand; `proto/fixtures/mcp` holds the recorded
//! request and reply transcripts both servers must produce.

pub mod app;
pub mod args;
mod error;
pub mod exec;
pub mod js;
pub mod json;
pub mod native;
pub mod serve;
pub mod server;
pub mod table;

pub use app::{run_child, run_stdio};
pub use error::{ArgsError, ServeError, TableError};
pub use server::{Exec, Ran, Server, Spill, Who};
