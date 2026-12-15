//! `obd`: the overbridge daemon. A Rust port of the TS server's single-instance, version-handshake and
//! `/status` rules (`src/server.ts`, `src/server-net.ts`, `src/version.ts`), run beside it as a sidecar.

pub mod daemon;
pub mod events;
pub mod files;
pub mod handler;
pub mod pass;
pub mod ticker;
pub mod upstream;
pub mod usage_pass;
pub mod usage_record;
pub mod version;
pub mod webhook;
pub mod webhook_run;
