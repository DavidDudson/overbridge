//! JavaScript package managers: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "js-package-managers",
    kind: Kind::Monorepo,
    detect: &[Marker::File("package.json")],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
