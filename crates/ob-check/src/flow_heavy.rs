//! Which commands count as heavy: they wait in the check queue.

use ob_shellview::invocations;

/// Package scripts that are heavy.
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
/// `cargo` subcommands that neither compile nor run tests.
const LIGHT_CARGO: &[&str] = &[
    "add",
    "clean",
    "deny",
    "fetch",
    "fmt",
    "generate-lockfile",
    "help",
    "locate-project",
    "machete",
    "metadata",
    "remove",
    "search",
    "sort",
    "tree",
    "update",
    "version",
];
/// `cargo` flags before the subcommand whose value is the next word.
const CARGO_VALUE_FLAGS: &[&str] = &["--color", "--config", "-C", "-Z"];
/// `just` flags that only list, print or format recipes.
const LIGHT_JUST_FLAGS: &[&str] = &[
    "--dump",
    "--evaluate",
    "--fmt",
    "--groups",
    "--help",
    "--list",
    "--show",
    "--summary",
    "--variables",
    "--version",
    "-V",
    "-h",
    "-l",
    "-s",
];
/// `just` flags that take the next word as their value.
const JUST_VALUE_FLAGS: &[&str] = &["--justfile", "--working-directory", "-d", "-f"];

/// The words that are not flags, `+toolchain` picks, `VAR=value` overrides or flag values.
fn positionals<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut words = args.iter().map(String::as_str);
    let mut out = Vec::new();

    while let Some(word) = words.next() {
        if value_flags.contains(&word) {
            words.next();
        } else if !word.starts_with(['-', '+']) && !word.contains('=') {
            out.push(word);
        }
    }

    out
}

/// Whether `cargo` only formats, reads or edits manifests.
fn is_light_cargo(args: &[String]) -> bool {
    positionals(args, CARGO_VALUE_FLAGS)
        .first()
        .is_none_or(|sub| LIGHT_CARGO.contains(sub))
}

/// Whether `just` only lists recipes or runs formatting ones. What any other recipe runs is unknown.
fn is_light_just(args: &[String]) -> bool {
    let recipes = positionals(args, JUST_VALUE_FLAGS);

    args.iter()
        .any(|arg| LIGHT_JUST_FLAGS.contains(&arg.as_str()))
        || (!recipes.is_empty()
            && recipes
                .iter()
                .all(|name| name.contains("fmt") || name.contains("format")))
}

/// Whether the nx target or script is light.
fn is_light(program: &str, args: &[String]) -> bool {
    let first = args
        .iter()
        .find(|lhs| !lhs.starts_with('-') || *lhs == "--version" || *lhs == "--help");

    if program == "nx" {
        return first.is_some_and(|fmt| LIGHT_NX.contains(&fmt.as_str()));
    }

    args.iter().any(|lhs| lhs == "--version" || lhs == "--help")
}

/// Whether the command compiles or runs a whole toolchain.
pub(crate) fn is_heavy(argv: &[String]) -> bool {
    invocations(argv, 0).iter().any(|inv| {
        if inv.is_package_script {
            let script = inv.program.split(':').next().unwrap_or_default();

            return HEAVY_SCRIPTS.contains(&script) && inv.program != "check";
        }

        match inv.program.as_str() {
            "cargo" => !is_light_cargo(&inv.args),
            "just" => !is_light_just(&inv.args),
            program => HEAVY_PROGRAMS.contains(&program) && !is_light(program, &inv.args),
        }
    })
}
