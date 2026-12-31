//! The GitHub forge: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "github",
    kind: Kind::Forge,
    detect: &[Marker::RemoteHost("github.com")],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
