//! Jira: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "jira",
    kind: Kind::Tickets,
    detect: &[Marker::Setting("project-management.name", "jira")],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
