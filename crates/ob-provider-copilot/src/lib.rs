//! The Copilot reviewer: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};

pub const PROVIDER: Provider = Provider {
    id: "copilot",
    kind: Kind::Review,
    detect: &[Marker::File(".github/copilot-instructions.md")],
    requires: &[],
    section: None,
    facts: Facts {
        bot_reviewers: &["copilot"],
        ..Facts::NONE
    },
};
