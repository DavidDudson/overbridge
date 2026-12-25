//! A stand-in for obd: the GUI runs against it with no server, repo or agent.
//!
//! A [`Scenario`] names canned replies: the frozen `proto/fixtures/gui` models or edge cases of them. A [`Server`] serves one on a
//! unix socket as obd does (`GET /view/*`, `GET /events`, `POST` answered with a 2xx); [`Server::switch`] swaps the scenario and
//! announces every view as changed. Nothing here reads a clock, a repo or a network, or names a toolkit.

mod code;
mod data;
mod reply;
mod scenario;
mod server;

pub use code::{DIFF_PATCH, TERMINAL_OUTPUT};
pub use reply::{Reply, Table};
pub use scenario::Scenario;
pub use server::Server;
