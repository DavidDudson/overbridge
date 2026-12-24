//! The overbridge MCP stdio server: tool list, schemas, per-caller scope, error text, long-reply spill and session marker.
//! Each call runs the CLI as a child unless served in process.
//!
//! The tool table is `proto/mcp-tools.json`, edited by hand; `proto/fixtures/mcp` holds the request and reply transcripts the server must
//! produce.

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

pub use app::{ServeError, run_child, run_stdio};
pub use server::{Exec, Ran, Server, Spill, Who};
