//! GitHub Issues: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "github-issues",
    kind: Kind::Tickets,
    detect: &[
        Marker::Setting("project-management.name", "github"),
        Marker::RemoteHost("github.com"),
    ],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
