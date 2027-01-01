//! What the engine needs to know about an Nx workspace.

use ob_provider::{CheckedProgram, EnvValue, EnvVar, Facts, Kind, Marker, Provider};
use ob_shellview::{Grammar, ToolFacts};

pub const PROVIDER: Provider = Provider {
    id: "nx",
    kind: Kind::Monorepo,
    detect: &[Marker::File("nx.json"), Marker::Dependency("nx")],
    requires: &[],
    section: None,
    facts: Facts {
        heavy_programs: &["nx"],
        check_env: &[
            EnvVar {
                name: "NX_DAEMON",
                value: EnvValue::Fixed("false"),
            },
            EnvVar {
                name: "NX_PARALLEL",
                value: EnvValue::Threads,
            },
            EnvVar {
                name: "NX_CACHE_DIRECTORY",
                value: EnvValue::CacheDir("nx-cache"),
            },
        ],
        require_check: &[CheckedProgram {
            at: 6,
            program: "nx",
        }],
        tool_names: ToolFacts {
            package_binaries: &["nx"],
            subcommands: &["nx"],
            grammars: &[Grammar::Targets {
                program: "nx",
                many: &["affected", "run-many"],
                one: "run",
            }],
            request_runners: &["nx"],
            ..ToolFacts::NONE
        },
        ..Facts::NONE
    },
};
