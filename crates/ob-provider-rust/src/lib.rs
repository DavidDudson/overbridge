//! What the engine needs to know about a Rust project.

use ob_provider::{Facts, Kind, LspServer, Marker, Provider};

pub const EXTENSIONS: &[&str] = &["rs"];

/// Every list of extensions a window colours.
pub const COLOURED: &[&[&str]] = &[EXTENSIONS];

pub const PROVIDER: Provider = Provider {
    id: "rust",
    kind: Kind::Language,
    detect: &[Marker::File("Cargo.toml")],
    requires: &[],
    section: None,
    facts: Facts {
        skills: &["persona-rust-best-practice"],
        heavy_programs: &["cargo"],
        contract_globs: &["**/Cargo.toml"],
        lsp_servers: &[LspServer {
            lang: "rust",
            command: "rust-analyzer",
            args: &[],
            root_markers: &["Cargo.toml"],
            extensions: &["rs"],
            outermost_root: true,
            ready_after_handshake: false,
            language_ids: &[],
            init_options: Some(
                r#"{"checkOnSave":false,"cargo":{"targetDir":"{target-dir}"},"files":{"watcher":"server"}}"#,
            ),
        }],
        ..Facts::NONE
    },
};
