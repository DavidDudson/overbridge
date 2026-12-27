//! What a client needs to reach `obd` without building it: where its files are, how builds compare, and the names on
//! the wire. `obd` re-exports these.

pub mod files;
pub mod handshake;
pub mod wire;
