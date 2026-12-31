//! TypeScript: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "typescript",
    kind: Kind::Language,
    detect: &[
        Marker::File("tsconfig.json"),
        Marker::Dependency("typescript"),
    ],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
