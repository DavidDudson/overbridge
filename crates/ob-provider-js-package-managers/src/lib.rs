//! JavaScript package managers: what it is and how a project shows it uses it.

use ob_provider::{Facts, Kind, Marker, Provider};
use ob_shellview::{PackageManager, ToolFacts};

pub const PROVIDER: Provider = Provider {
    id: "js-package-managers",
    kind: Kind::Monorepo,
    detect: &[Marker::File("package.json")],
    requires: &[],
    section: None,
    facts: Facts {
        tool_names: ToolFacts {
            runners: &["npx", "pnpx", "bunx"],
            package_managers: &[
                PackageManager {
                    name: "pnpm",
                    runner_subcommands: &["dlx"],
                    has_workspace_subcommand: false,
                    has_own_test_runner: false,
                },
                PackageManager {
                    name: "npm",
                    runner_subcommands: &["exec", "dlx"],
                    has_workspace_subcommand: false,
                    has_own_test_runner: false,
                },
                PackageManager {
                    name: "yarn",
                    runner_subcommands: &["dlx"],
                    has_workspace_subcommand: true,
                    has_own_test_runner: false,
                },
                PackageManager {
                    name: "bun",
                    runner_subcommands: &["x"],
                    has_workspace_subcommand: false,
                    has_own_test_runner: true,
                },
            ],
            subcommands: &["bun", "bunx", "npm", "pnpm", "yarn"],
            request_interpreters: &["node", "nodejs", "bun"],
            request_runners: &["npm", "npx", "pnpm", "pnpx", "yarn", "corepack"],
            ..ToolFacts::NONE
        },
        ..Facts::NONE
    },
};
