//! The Nx monorepo tool: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "nx",
    kind: Kind::Monorepo,
    detect: &[Marker::File("nx.json"), Marker::Dependency("nx")],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
