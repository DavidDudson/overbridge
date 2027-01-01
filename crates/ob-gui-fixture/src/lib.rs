//! A stand-in for obd: the GUI runs against it with no server, repo or agent.
//!
//! A [`Scenario`] names canned replies: the frozen `proto/fixtures/gui` models or edge cases of them. A [`Server`] serves one on a
//! unix socket as obd does (`GET /view/*`, `GET /events`, `POST` answered with a 2xx); [`Server::switch`] swaps the scenario and
//! announces every view as changed. A second socket stands in for obd's session
//! host ([`Server::session_sock`]): scripted output and echoed input, and no process. An action or
//! [`Server::advance`] may step a scenario, replacing some views and announcing those. Nothing here reads a clock, a repo or a network, or names a toolkit.

mod chat;
mod code;
mod data;
mod host;
mod reply;
mod scenario;
mod server;
mod steps;
mod wire;

pub use code::{DIFF_PATCH, TERMINAL_OUTPUT};
pub use reply::{Reply, Table};
pub use scenario::Scenario;
pub use server::Server;
