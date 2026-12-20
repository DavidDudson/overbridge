//! Which commands count as heavy (`src/heavy.ts`): they wait in the check queue.

use ob_shellview::invocations;

/// `DEFAULT_REQUIRE_CHECK_SCRIPTS`: package scripts that are heavy.
const HEAVY_SCRIPTS: [&str; 10] = [
    "build",
    "test",
    "lint",
    "typecheck",
    "e2e",
    "compile",
    "check",
    "verify",
    "ci",
    "tsc",
];
/// Programs that compile or bundle code or run a test suite.
const HEAVY_PROGRAMS: &[&str] = &[
    "ng",
    "ngc",
    "ng-packagr",
    "nx",
    "tsc",
    "vue-tsc",
    "karma",
    "cypress",
    "playwright",
    "webpack",
    "vite",
    "esbuild",
    "rollup",
    "rspack",
    "turbo",
    "storybook",
    "vitest",
    "jest",
    "bun test",
];
/// `nx` subcommands that only read the project graph or configuration.
const LIGHT_NX: &[&str] = &[
    "graph",
    "show",
    "list",
    "report",
    "reset",
    "daemon",
    "format:check",
    "format:write",
    "format",
    "connect",
    "login",
    "logout",
    "init",
    "--version",
    "-v",
    "--help",
    "-h",
];

/// `isLight` of `src/heavy.ts`.
fn is_light(program: &str, args: &[String]) -> bool {
    let first = args
        .iter()
        .find(|lhs| !lhs.starts_with('-') || *lhs == "--version" || *lhs == "--help");

    if program == "nx" {
        return first.is_some_and(|fmt| LIGHT_NX.contains(&fmt.as_str()));
    }

    args.iter().any(|lhs| lhs == "--version" || lhs == "--help")
}

/// `isHeavy` of `src/heavy.ts`: whether the command compiles or runs a whole toolchain.
pub(crate) fn is_heavy(argv: &[String]) -> bool {
    invocations(argv, 0).iter().any(|inv| {
        if inv.is_package_script {
            let script = inv.program.split(':').next().unwrap_or_default();

            return HEAVY_SCRIPTS.contains(&script) && inv.program != "check";
        }

        HEAVY_PROGRAMS.contains(&inv.program.as_str()) && !is_light(&inv.program, &inv.args)
    })
}
