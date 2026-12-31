//! The `CodeRabbit` reviewer: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "coderabbit",
    kind: Kind::Review,
    detect: &[
        Marker::File(".coderabbit.yaml"),
        Marker::File(".coderabbit.yml"),
    ],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
