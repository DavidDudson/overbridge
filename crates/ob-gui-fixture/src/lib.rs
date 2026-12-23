//! A stand-in for obd that the GUI can run against with no server, repo or agent behind it.
//!
//! A [`Scenario`] names a set of canned replies: the frozen `proto/fixtures/gui` models, or those models stretched into an
//! edge case (many workspaces, long or non-Latin text, failing CI, server errors, an older server, no server). A [`Server`]
//! serves one on a unix socket the way obd does (`GET /view/*`, `GET /events`, `POST` answered with a 2xx), and
//! [`Server::switch`] swaps the scenario and announces every view as changed, so a running window redraws with no restart.
//! Nothing here reads a clock, a repo or a network, and nothing here names a toolkit.

mod code;
mod data;
mod reply;
mod scenario;
mod server;

pub use code::{DIFF_PATCH, TERMINAL_OUTPUT};
pub use reply::{Reply, Table};
pub use scenario::Scenario;
pub use server::Server;
