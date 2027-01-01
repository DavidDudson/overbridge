//! Which commands count as heavy: they wait in the check queue.

use ob_provider::Registry;
use ob_shellview::Vocabulary;
use ob_shellview::invocations;

use crate::changed::Planner;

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
const JUST_VALUE_FLAGS: &[&str] = &[
    "--color",
    "--dotenv-filename",
    "--dotenv-path",
    "--justfile",
    "--shell",
    "--working-directory",
    "-d",
    "-f",
];

/// The words, with their place, that are not flags, `+toolchain` picks, `VAR=value` overrides or flag values.
fn positionals<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<(usize, &'a str)> {
    let mut words = args.iter().map(String::as_str).enumerate();
    let mut out = Vec::new();

    while let Some((at, word)) = words.next() {
        if word == "--set" {
            words.next();
            words.next();
        } else if value_flags.contains(&word) {
            words.next();
        } else if !word.starts_with(['-', '+']) && !word.contains('=') {
            out.push((at, word));
        }
    }

    out
}

/// Whether `just` only lists recipes or runs formatting ones. What any other recipe runs is unknown.
fn is_light_just(args: &[String]) -> bool {
    let recipes = positionals(args, JUST_VALUE_FLAGS);

    // words after the first recipe are its own arguments
    let end = recipes.first().map_or(args.len(), |(at, _)| *at);

    args.iter()
        .take(end)
        .any(|arg| LIGHT_JUST_FLAGS.contains(&arg.as_str()))
        || (!recipes.is_empty() && recipes.iter().all(|(_, name)| is_format_recipe(name)))
}

/// Whether a recipe name has a `fmt` or `format` word and none that says it compiles or tests.
fn is_format_recipe(name: &str) -> bool {
    let words = || name.split(['-', '_', ':']);

    words().any(|word| matches!(word, "fmt" | "format"))
        && !words().any(|word| matches!(word, "build" | "clippy" | "lint" | "test"))
}

/// Whether a program was only asked for its version or help.
fn is_light(args: &[String]) -> bool {
    args.iter().any(|lhs| lhs == "--version" || lhs == "--help")
}

/// Whether the command runs cargo, itself or through a `just` recipe.
pub(crate) fn uses_cargo(argv: &[String], vocabulary: Vocabulary) -> bool {
    invocations(argv, 0, vocabulary)
        .iter()
        .any(|inv| !inv.is_package_script && matches!(inv.program.as_str(), "cargo" | "just"))
}

/// Whether the command compiles or runs a whole toolchain.
#[must_use]
pub fn is_heavy(providers: Registry, planners: &[Planner], argv: &[String]) -> bool {
    invocations(argv, 0, providers.vocabulary())
        .iter()
        .any(|inv| {
            if inv.is_package_script {
                let script = inv.program.split(':').next().unwrap_or_default();

                return HEAVY_SCRIPTS.contains(&script) && inv.program != "check";
            }

            match inv.program.as_str() {
                "just" => !is_light_just(&inv.args),
                program => planners
                    .iter()
                    .find_map(|planner| (planner.heavy)(program, &inv.args))
                    .unwrap_or_else(|| {
                        providers.heavy_programs().any(|heavy| heavy == program)
                            && !is_light(&inv.args)
                    }),
            }
        })
}
