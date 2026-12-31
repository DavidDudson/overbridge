//! Git hook frameworks: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "git-hooks",
    kind: Kind::Hooks,
    detect: &[
        Marker::File(".pre-commit-config.yaml"),
        Marker::File("lefthook.yml"),
        Marker::File("lefthook.yaml"),
        Marker::File(".lefthook.yml"),
        Marker::File(".lefthook.yaml"),
        Marker::File(".husky/*"),
    ],
    requires: &[],
    section: None,
    facts: Facts::NONE,
};
