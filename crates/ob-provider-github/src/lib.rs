//! The GitHub forge: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};
use ob_shellview::{CheckKind, ToolFacts};

pub const PROVIDER: Provider = Provider {
    id: "github",
    kind: Kind::Forge,
    detect: &[Marker::RemoteHost("github.com")],
    requires: &[],
    section: None,
    facts: Facts {
        tool_names: ToolFacts {
            subcommands: &["gh"],
            second_level: &[(
                "gh",
                &[
                    "pr", "issue", "run", "repo", "release", "workflow", "stack", "project",
                    "label", "auth", "cache",
                ],
            )],
            kind_programs: &[(CheckKind::Git, &["gh"])],
            ..ToolFacts::NONE
        },
        ..Facts::NONE
    },
};
