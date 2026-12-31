//! Rust crates: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "rust",
    kind: Kind::Language,
    detect: &[Marker::File("Cargo.toml")],
    requires: &[],
    section: None,
    facts: Facts {
        skills: &["persona-rust-best-practice"],
        ..Facts::NONE
    },
};
