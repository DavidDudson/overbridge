//! The tool a check command runs and what it targets, read with the shell parser. Only plain names are kept.

use ob_shellview::Vocabulary;
use ob_shellview::{Invocation, command_invocations, redact_command};

const MAX_TARGETS: usize = 32;
const MAX_NAME: usize = 120;
/// The most characters `redact_command` returns.
const REDACTED_CAP: usize = 500;
const SKIPPED_PROGRAMS: [&str; 5] = ["cd", "export", "set", "source", "true"];
const CARGO_VALUE_FLAGS: [&str; 6] = [
    "--color",
    "--config",
    "--manifest-path",
    "--target-dir",
    "-Z",
    "-C",
];
/// Programs whose plain arguments name spec files.
/// Test runners no provider owns whose arguments name spec files.
const SPEC_RUNNERS: [&str; 1] = ["pytest"];
const SPEC_VALUE_FLAGS: [&str; 19] = [
    "-c",
    "-k",
    "-m",
    "-p",
    "-t",
    "--changed",
    "--deselect",
    "--environment",
    "--ignore",
    "--project",
    "--reporter",
    "--testNamePattern",
    "--config",
    "--root",
    "--dir",
    "--setupFiles",
    "--outputFile",
    "--rootdir",
    "--exclude",
];
const SPEC_EXTENSIONS: [&str; 9] = ["ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "rs", "go"];

/// What a command runs, as recorded on its check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Targets {
    pub(crate) tool: String,
    /// Cargo packages, Nx projects or spec files.
    pub(crate) targets: Vec<String>,
}

/// A plain relative name; anything else could carry a path outside the repo or a value.
fn name(word: &str) -> Option<String> {
    let plain = !word.is_empty()
        && word.len() <= MAX_NAME
        && !word.starts_with(['-', '/', '.', '~'])
        && word
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_@./:+-".contains(ch));

    plain.then(|| word.to_owned())
}

/// The values of `flags`, as `-p a`, `-p=a` and `--package=a`, up to `--`.
fn values<'a>(args: &'a [String], flags: &[&str]) -> impl Iterator<Item = &'a str> {
    let own = args.split(|word| word == "--").next().unwrap_or_default();

    own.iter().enumerate().filter_map(move |(at, word)| {
        if flags.contains(&word.as_str()) {
            return own.get(at.saturating_add(1)).map(String::as_str);
        }

        word.split_once('=')
            .and_then(|(flag, value)| flags.contains(&flag).then_some(value))
    })
}

/// The words that are neither a flag nor the value of one in `value_flags`, up to `--`.
fn positionals<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let own = args.split(|word| word == "--").next().unwrap_or_default();

    own.iter()
        .enumerate()
        .filter(|(at, word)| {
            let taken = at
                .checked_sub(1)
                .and_then(|before| own.get(before))
                .is_some_and(|before| value_flags.contains(&before.as_str()));

            !taken && !word.starts_with(['-', '+'])
        })
        .map(|(_, word)| word.as_str())
        .collect()
}

fn cargo(args: &[String]) -> (String, Vec<String>) {
    let words = positionals(args, &CARGO_VALUE_FLAGS);
    let sub = words.first().copied().unwrap_or_default();
    let packages = values(args, &["-p", "--package"])
        .filter_map(name)
        .collect();

    (format!("cargo {sub}"), packages)
}

/// Every word each of `flags` takes, up to the next flag or `--`, split on commas.
fn lists(args: &[String], flags: &[&str]) -> Vec<String> {
    let own = args.split(|word| word == "--").next().unwrap_or_default();

    own.iter()
        .enumerate()
        .flat_map(|(at, word)| {
            let (flag, inline) = word
                .split_once('=')
                .map_or((word.as_str(), None), |(flag, value)| (flag, Some(value)));
            let listed = flags.contains(&flag);
            let rest = own
                .iter()
                .skip(at.saturating_add(1))
                .take_while(move |next| listed && inline.is_none() && !next.starts_with('-'))
                .map(String::as_str);

            inline.filter(|_| listed).into_iter().chain(rest)
        })
        .flat_map(|value| value.split(','))
        .filter_map(name)
        .collect()
}

/// Whether `word` may be the value of the flag before it.
fn follows_flag(args: &[String], word: &str) -> bool {
    args.iter()
        .zip(args.iter().skip(1))
        .any(|(before, next)| next == word && before.starts_with('-') && !before.contains('='))
}

fn nx(args: &[String]) -> (String, Vec<String>) {
    let words = positionals(
        args,
        &[
            "-t",
            "--target",
            "--targets",
            "-p",
            "--projects",
            "-c",
            "--configuration",
            "--base",
            "--head",
            "--exclude",
            "--parallel",
            "--maxParallel",
            "--output-style",
            "--outputStyle",
        ],
    );
    let first = words.first().copied().unwrap_or_default();
    let (task, projects) = match first {
        "run" => {
            let mut parts = words.get(1).copied().unwrap_or_default().split(':');
            let project = parts.next().and_then(name);

            (
                parts.next().unwrap_or_default().to_owned(),
                project.into_iter().collect(),
            )
        }
        "run-many" | "affected" => (
            lists(args, &["-t", "--target", "--targets"]).join("+"),
            lists(args, &["-p", "--projects"]),
        ),
        task => (
            task.to_owned(),
            words
                .get(1)
                .copied()
                .filter(|project| !follows_flag(args, project))
                .and_then(name)
                .into_iter()
                .collect(),
        ),
    };

    (format!("nx {task}"), projects)
}

/// A spec file, without the test id or line a runner accepts after it.
fn spec_file(word: &str) -> Option<String> {
    let file = word.split("::").next().unwrap_or(word);
    let file = file.split(':').next().unwrap_or(file);
    let file = file.strip_prefix("./").unwrap_or(file);
    let is_source = file
        .rsplit_once('.')
        .is_some_and(|(_, extension)| SPEC_EXTENSIONS.contains(&extension));

    // a bare folder reads like any other value, a secret included
    is_source.then(|| name(file)).flatten()
}

fn of(call: &Invocation, vocabulary: Vocabulary) -> (String, Vec<String>) {
    let program = call.program.rsplit('/').next().unwrap_or_default();

    if let Some(manager) = call.manager.as_deref().filter(|_| call.is_package_script) {
        // `bun test` is bun's own runner, not the script of that name
        let runs = if manager == "bun" { "bun run" } else { manager };

        return (format!("{runs} {program}"), Vec::new());
    }
    match program {
        "cargo" => cargo(&call.args),
        "nx" => nx(&call.args),
        "just" | "make" => {
            let recipe = positionals(&call.args, &["-f", "--justfile", "-C", "-j"])
                .into_iter()
                .find(|word| !word.contains('='))
                .unwrap_or_default();

            (format!("{program} {recipe}"), Vec::new())
        }
        runner if SPEC_RUNNERS.contains(&runner) || vocabulary.names_spec_files(runner) => (
            runner.to_owned(),
            positionals(&call.args, &SPEC_VALUE_FLAGS)
                .into_iter()
                .filter_map(spec_file)
                .collect(),
        ),
        other => (other.to_owned(), Vec::new()),
    }
}

/// The tool and targets of the first program `command` runs; none when it has no plain name.
#[must_use]
pub(crate) fn targets_of(command: &str, vocabulary: Vocabulary) -> Option<Targets> {
    let blanked = redact_command(command);
    // a command cut at the redaction cap may end in half a name
    let cut = blanked.chars().count() >= REDACTED_CAP;
    let call = command_invocations(&blanked, vocabulary)
        .into_iter()
        .find(|call| !SKIPPED_PROGRAMS.contains(&call.program.as_str()))?;
    let (tool, found) = of(&call, vocabulary);
    let tool = tool.trim_end();
    let plain = tool
        .split(' ')
        .all(|word| name(word.strip_prefix("./").unwrap_or(word)).is_some());
    let targets = found
        .iter()
        .enumerate()
        .filter(|_| !cut)
        .filter(|(at, target)| !found.iter().take(*at).any(|seen| seen == *target))
        .map(|(_, target)| target.clone())
        .take(MAX_TARGETS)
        .collect();

    plain.then(|| Targets {
        tool: tool.to_owned(),
        targets,
    })
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::cargo_packages("cargo test -p ob-check --package=ob-proto record", "cargo test", &["ob-check", "ob-proto"])]
    #[case::cargo_toolchain("cargo +nightly --color always clippy -p a -- -D warnings", "cargo clippy", &["a"])]
    #[case::cargo_nextest("cargo nextest run -p a", "cargo nextest", &["a"])]
    #[case::cargo_unscoped("cargo build", "cargo build", &[])]
    #[case::wrapped("env CI=1 timeout 60 cargo test -p a", "cargo test", &["a"])]
    #[case::nx_run("nx run web:test:ci", "nx test", &["web"])]
    #[case::nx_short("pnpm nx lint web --fix", "nx lint", &["web"])]
    #[case::nx_many("nx run-many -t lint -p web,api", "nx lint", &["web", "api"])]
    #[case::nx_words("nx run-many -t test -p web api", "nx test", &["web", "api"])]
    #[case::nx_tasks("nx affected -t lint test", "nx lint+test", &[])]
    #[case::nx_configuration("nx build --configuration production web", "nx build", &["web"])]
    #[case::changed_base("vitest run --changed origin/main", "vitest", &[])]
    #[case::excluded("pytest --ignore tests/slow.py -k api/users tests/a.py", "pytest", &["tests/a.py"])]
    #[case::no_opaque_values("pytest --password ab/Cd9 tests/a.py", "pytest", &["tests/a.py"])]
    #[case::nx_flag_value("nx test --testFile a.spec.ts", "nx test", &[])]
    #[case::bun_script("bun run test", "bun run test", &[])]
    #[case::recipe_variable("just CI=1 test", "just test", &[])]
    #[case::nx_affected("nx affected -t test --base=origin/main", "nx test", &[])]
    #[case::vitest("vitest run src/a.spec.ts ./b.test.ts:12 -t name --config vite.config.ts", "vitest", &["src/a.spec.ts", "b.test.ts"])]
    #[case::pytest("pytest tests/test_a.py::test_one -k x", "pytest", &["tests/test_a.py"])]
    #[case::bun("bun test a.spec.ts", "bun test", &["a.spec.ts"])]
    #[case::script("pnpm --filter web build", "pnpm build", &[])]
    #[case::recipe("just rs-clippy", "just rs-clippy", &[])]
    #[case::after_cd("cd web && vitest run a.spec.ts", "vitest", &["a.spec.ts"])]
    #[case::no_outside_paths("vitest run /home/me/a.spec.ts ../b.spec.ts", "vitest", &[])]
    #[case::no_values("cargo test -p $SECRET", "cargo test", &[])]
    fn reads_the_tool_and_its_targets(
        #[case] command: &str,
        #[case] tool: &str,
        #[case] targets: &[&str],
    ) {
        let want = Targets {
            tool: tool.to_owned(),
            targets: targets.iter().map(|target| (*target).to_owned()).collect(),
        };

        assert_eq!(targets_of(command, WORDS), Some(want));
    }

    #[test]
    fn a_command_cut_at_the_cap_names_no_target() {
        let long = format!("cargo test -p a {}", "x ".repeat(300));

        assert_eq!(
            targets_of(&long, WORDS).map(|found| found.targets),
            Some(Vec::new())
        );
    }

    #[test]
    fn an_empty_command_has_no_tool() {
        assert_eq!(targets_of("", WORDS), None);
    }
}
