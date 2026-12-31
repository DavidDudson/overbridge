//! GitHub Actions: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "github-actions",
    kind: Kind::Ci,
    detect: &[Marker::File(".github/workflows/*")],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
