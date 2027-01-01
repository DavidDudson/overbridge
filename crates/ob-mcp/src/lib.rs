//! The overbridge MCP stdio server. The tool table is `proto/mcp-tools.json`, edited by hand; the server must produce
//! the `proto/fixtures/mcp` transcripts.

pub mod app;
pub mod args;
pub mod exec;
pub mod js;
pub mod json;
pub mod native;
mod record;
pub mod serve;
pub mod server;
pub mod table;

pub use app::{ServeError, run_child, run_forwarding, run_stdio};
pub use native::{ServeHistory, from_files};
pub use server::{Exec, Ran, Server, Spill, Who};
