//! Refuse an unscoped nx, vitest, cargo, just or package-script run before it queues. Reads `argv` through
//! [`ob_shellview::invocations`] and names the first call that runs every project or every test.

use ob_shellview::Vocabulary;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::LazyLock;

use ob_shellview::js::{self, is_match, re};
use ob_shellview::{Invocation, invocations};
use regress::Regex;

/// The rule a refused command broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    RunManyAll,
    RunManyTooMany,
    AffectedAll,
    UnscopedTest,
    SkipCache,
    CargoWorkspace,
    FullSuite,
    UnscopedLint,
}

impl Rule {
    /// The rule's name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunManyAll => "run-many-all",
            Self::RunManyTooMany => "run-many-too-many",
            Self::AffectedAll => "affected-all",
            Self::UnscopedTest => "unscoped-test",
            Self::SkipCache => "skip-cache",
            Self::CargoWorkspace => "cargo-workspace",
            Self::FullSuite => "full-suite",
            Self::UnscopedLint => "unscoped-lint",
        }
    }
}

/// Why a command is unscoped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub rule: Rule,
    /// Why the run is unscoped, naming the words that make it so.
    pub reason: String,
    /// The nx target, when the command names one; it fills in the suggested `nx affected`.
    pub target: Option<String>,
}

const TEST_TARGETS: [&str; 2] = ["test", "test:unit"];
const TEST_RUNNERS: [&str; 2] = ["vitest", "jest"];

const TEST_VALUE_FLAGS: [&str; 17] = [
    "--config",
    "-c",
    "--reporter",
    "--outputFile",
    "--project",
    "--root",
    "-r",
    "--dir",
    "--base",
    "--head",
    "--environment",
    "--pool",
    "--shard",
    "--configuration",
    "--testNamePattern",
    "-t",
    "--include",
];

static SKIP_CACHE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^--skip-?nx-?cache(?:=(?!false$).*)?$", "i"));
static SKIP_CACHE_ENV: LazyLock<Regex> =
    LazyLock::new(|| re(r"^NX_SKIP_NX_CACHE=(?!false$|0$|$)", "i"));
static SPEC_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"\.(?:spec|test)\.[cm]?[jt]sx?$", ""));
static SCOPED_TEST_FLAG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^--(?:changed|related|onlyChanged|findRelatedTests|testFile|testPathPattern)(?:=|$)|^-o$",
        "",
    )
});
static GLOB_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| re(r"\.(?:\{?(?:spec|test)\b.*|[cm]?[jt]sx?|\{[^}]*\})$", "i"));
static GLOB_WILDCARD_STEM: LazyLock<Regex> = LazyLock::new(|| re(r"[*?[]|[!+@]\(", ""));

/// `-p`/`--projects` with an optional `=list`, as a flag-matching pattern for [`flag_values`].
pub static PROJECTS_FLAG: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:-p|--projects)(?:=(.*))?$", ""));
/// `-t`/`--target`/`--targets` with an optional `=list`.
pub static TARGETS_FLAG: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:-t|--targets?)(?:=(.*))?$", ""));

/// `eslint` flags that take the next word as their value.
const ESLINT_VALUE_FLAGS: [&str; 24] = [
    "-c",
    "--config",
    "--ext",
    "--fix-type",
    "--flag",
    "--plugin",
    "--suppressions-location",
    "--rule",
    "--rulesdir",
    "--ignore-pattern",
    "--ignore-path",
    "--max-warnings",
    "-f",
    "--format",
    "-o",
    "--output-file",
    "--cache-location",
    "--cache-strategy",
    "--parser",
    "--parser-options",
    "--env",
    "--global",
    "--concurrency",
    "--report-unused-disable-directives-severity",
];
/// `eslint` flags that print something or read stdin instead of linting the project.
const ESLINT_IDLE_FLAGS: [&str; 8] = [
    "-h",
    "--help",
    "-v",
    "--version",
    "--env-info",
    "--print-config",
    "--inspect-config",
    "--stdin",
];
static LINT_FILE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\.(?:[cm]?[jt]sx?|vue|svelte|astro|html|json5?|jsonc|ya?ml|md)$",
        "i",
    )
});

/// `cargo` flags that come before the subcommand and take the next word as their value.
const CARGO_VALUE_FLAGS: [&str; 4] = ["--color", "--config", "-C", "-Z"];
/// `just` flags that list, print or plan a recipe without running it.
const JUST_IDLE_FLAGS: [&str; 6] = ["--list", "-l", "--show", "-s", "--dry-run", "-n"];

/// The index of the first word at or after `from` that does not start with `-`; `words.len()` when none.
fn first_positional(words: &[String], from: usize) -> usize {
    words
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, writer)| !writer.starts_with('-'))
        .map_or(words.len(), |(idx, _)| idx)
}

/// The values of a list flag (`-p a,b`, `-p a b`, `--projects=a,b`), split on commas; `None` when the flag is absent.
#[must_use]
pub fn flag_values(args: &[String], flag: &Regex) -> Option<Vec<String>> {
    let mut lists: Vec<Vec<&str>> = Vec::new();

    for (idx, writer) in args.iter().enumerate() {
        let Some(msg) = flag.find(writer) else {
            continue;
        };

        if let Some(value) = js::group(&msg, writer, 1) {
            lists.push(vec![value]);
            continue;
        }

        let tail = args.get(idx.saturating_add(1)..).unwrap_or_default();
        let end = tail
            .iter()
            .position(|elem| elem.starts_with('-'))
            .unwrap_or(tail.len());

        lists.push(tail.iter().take(end).map(String::as_str).collect());
    }

    if lists.is_empty() {
        return None;
    }

    Some(
        lists
            .into_iter()
            .flatten()
            .flat_map(|val| val.split(','))
            .map(|val| js::trim(val).to_owned())
            .filter(|val| !val.is_empty())
            .collect(),
    )
}

/// A path that names a spec file or a folder below the project root. `.` and `./` are the whole
/// project, and a word starting with `@` or holding `:` is an nx project or target, not a path.
fn is_narrow_path(word: &str) -> bool {
    let trimmed = word
        .strip_prefix("./")
        .unwrap_or(word)
        .trim_end_matches('/');
    let is_project_name = word.starts_with('@') || word.contains(':');

    is_match(&SPEC_FILE, word)
        || (word.contains('/') && !is_project_name && !trimmed.is_empty() && trimmed != ".")
}

/// The values of every `--include=<glob>` and `--include <glob>`, whole: a brace glob keeps its commas.
fn include_values(args: &[String]) -> Vec<&str> {
    args.iter()
        .enumerate()
        .filter_map(|(idx, writer)| {
            if let Some(value) = writer.strip_prefix("--include=") {
                return Some(value);
            }

            let next = args.get(idx.saturating_add(1))?;

            (writer == "--include" && !next.starts_with('-')).then_some(next.as_str())
        })
        .collect()
}

/// An `--include` glob that picks out particular files: a file stem with no wildcard, or a literal
/// folder path two levels deep. A glob that can match every spec or is negated is not narrow.
fn is_narrow_include(glob: &str) -> bool {
    if glob.starts_with('!') {
        return false;
    }

    let stripped = glob.strip_prefix("./").unwrap_or(glob);
    let mut segments: Vec<&str> = stripped.split('/').collect();
    let last = segments.pop().unwrap_or("");
    let stem = js::replace_with(&GLOB_SUFFIX, last, false, |_| String::new());
    let literal_folders = segments
        .iter()
        .position(|text| text.contains(['*', '?', '{']))
        .unwrap_or(segments.len());

    (!stem.is_empty() && !is_match(&GLOB_WILDCARD_STEM, &stem)) || literal_folders >= 2
}

/// A test run narrowed to changed files, related files, or named spec files or folders.
fn test_scoped(args: &[String]) -> bool {
    let includes = include_values(args);

    if !includes.is_empty() && includes.iter().all(|guard| is_narrow_include(guard)) {
        return true;
    }

    args.iter().enumerate().any(|(idx, writer)| {
        let is_flag_value = idx > 0
            && args
                .get(idx.saturating_sub(1))
                .is_some_and(|path| TEST_VALUE_FLAGS.contains(&path.as_str()));

        is_match(&SCOPED_TEST_FLAG, writer)
            || writer == "related"
            || (!writer.starts_with('-') && !is_flag_value && is_narrow_path(writer))
    })
}

fn unscoped_test(what: &str, target: &str) -> Refusal {
    Refusal {
        rule: Rule::UnscopedTest,
        reason: format!("{what} runs every test"),
        target: Some(target.to_owned()),
    }
}

/// `args` without `-p`/`--projects` and their values, which pick projects and narrow no test.
fn without_projects(args: &[String]) -> Vec<String> {
    args.iter()
        .enumerate()
        .filter(|(idx, writer)| {
            let owner = args
                .iter()
                .take(idx.saturating_add(1))
                .rfind(|elem| elem.starts_with('-'))
                .filter(|other| *other != *writer);

            !is_match(&PROJECTS_FLAG, writer)
                && !owner
                    .is_some_and(|other| is_match(&PROJECTS_FLAG, other) && !other.contains('='))
        })
        .map(|(_, writer)| writer.clone())
        .collect()
}

fn run_many_refusal(args: &[String], max_projects: usize, targets: &[String]) -> Option<Refusal> {
    let target = targets.first().map_or("<target>", String::as_str);
    let projects = flag_values(args, &PROJECTS_FLAG).unwrap_or_default();

    if projects.is_empty() || args.iter().any(|left| left == "--all") {
        return Some(Refusal {
            rule: Rule::RunManyAll,
            reason: "nx run-many with no -p/--projects runs every project".to_owned(),
            target: Some(target.to_owned()),
        });
    }

    if let Some(pattern) = projects
        .iter()
        .find(|path| path.contains('*') || path.starts_with("tag:"))
    {
        return Some(Refusal {
            rule: Rule::RunManyTooMany,
            reason: format!(
                "nx run-many -p {pattern} is a pattern that can match any number of projects"
            ),
            target: Some(target.to_owned()),
        });
    }

    if projects.len() > max_projects {
        return Some(Refusal {
            rule: Rule::RunManyTooMany,
            reason: format!(
                "nx run-many -p lists {} projects, over the cap of {max_projects} (check-scope.max-projects)",
                projects.len()
            ),
            target: Some(target.to_owned()),
        });
    }

    let test = targets
        .iter()
        .find(|item| TEST_TARGETS.contains(&item.as_str()))?;

    (!test_scoped(&without_projects(args)))
        .then(|| unscoped_test(&format!("nx run-many -t {test}"), test))
}

fn nx_refusal(args: &[String], max_projects: usize) -> Option<Refusal> {
    let sub_at = first_positional(args, 0);
    let sub = args.get(sub_at).map(String::as_str);
    let targets = flag_values(args, &TARGETS_FLAG).unwrap_or_default();

    if sub == Some("run-many") {
        return run_many_refusal(args, max_projects, &targets);
    }

    if let Some(sub) = sub.filter(|text| *text == "affected" || text.starts_with("affected:")) {
        let target = targets
            .first()
            .map(String::as_str)
            .or_else(|| sub.split(':').nth(1))
            .unwrap_or("<target>");

        return args.iter().any(|left| left == "--all").then(|| Refusal {
            rule: Rule::AffectedAll,
            reason: "nx affected --all runs every project".to_owned(),
            target: Some(target.to_owned()),
        });
    }

    let sub_index = sub.and_then(|text| args.iter().position(|left| left == text));
    let project_at = first_positional(args, sub_index.map_or(0, |idx| idx.saturating_add(1)));
    let run_target = if sub == Some("run") {
        args.get(project_at)
    } else {
        None
    };
    let named: Option<String> = run_target.map_or_else(
        || sub.map(str::to_owned),
        |item| Some(item.split(':').skip(1).collect::<Vec<_>>().join(":")),
    );
    let filters: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(idx, _)| Some(*idx) != sub_index && *idx != project_at)
        .map(|(_, writer)| writer.clone())
        .collect();

    let named =
        named.filter(|count| !count.is_empty() && TEST_TARGETS.contains(&count.as_str()))?;

    (!test_scoped(&filters)).then(|| unscoped_test(&format!("nx {named}"), &named))
}

/// A named file, not a folder or a glob: a folder can hold the whole project.
fn is_lint_file(word: &str) -> bool {
    is_match(&LINT_FILE, word) && !word.contains(['*', '{'])
}

fn eslint_scoped(args: &[String]) -> bool {
    if args
        .iter()
        .any(|word| ESLINT_IDLE_FLAGS.contains(&word.as_str()))
    {
        return true;
    }
    let is_value = |idx: usize| {
        idx.checked_sub(1)
            .and_then(|before| args.get(before))
            .is_some_and(|flag| ESLINT_VALUE_FLAGS.contains(&flag.as_str()))
    };
    let mut paths = args
        .iter()
        .enumerate()
        .filter(|(idx, word)| !word.starts_with('-') && !is_value(*idx))
        .map(|(_, word)| word.as_str())
        .peekable();

    paths.peek().is_some() && paths.all(is_lint_file)
}

fn is_lint_target(target: &str) -> bool {
    target == "lint" || target.starts_with("lint:")
}

/// The lint target an `nx` call runs: `lint`, `run p:lint`, `p:lint`, `run-many -t lint` or `affected -t lint`.
fn nx_lint_target(args: &[String]) -> Option<String> {
    let sub_at = first_positional(args, 0);
    let sub = args.get(sub_at)?.as_str();
    let listed = flag_values(args, &TARGETS_FLAG).unwrap_or_default();

    if let Some(target) = listed.into_iter().find(|target| is_lint_target(target)) {
        return Some(target);
    }
    let spec = match sub {
        "run" => args.get(first_positional(args, sub_at.saturating_add(1)))?,
        _ => args.get(sub_at)?,
    };
    let target = match spec.split_once(':') {
        Some(("affected" | "run-many", target)) => target,
        Some(_) if is_lint_target(spec) => spec,
        Some((_, target)) => target,
        None => spec,
    };

    is_lint_target(target).then(|| target.to_owned())
}

fn lint_call_refusal(call: &Invocation) -> Option<Refusal> {
    let what = match call.program.as_str() {
        "eslint" if !eslint_scoped(&call.args) => "eslint with no file paths".to_owned(),
        "nx" => format!("nx {}", nx_lint_target(&call.args)?),
        _ => return None,
    };

    Some(Refusal {
        rule: Rule::UnscopedLint,
        reason: format!("{what} lints whole projects (check-scope.lint: changed)"),
        target: Some("lint".to_owned()),
    })
}

/// Why `argv` lints whole projects rather than named files, or `None`. Only asked under `check-scope.lint: changed`.
#[must_use]
pub fn find_lint_refusal(argv: &[String], vocabulary: Vocabulary) -> Option<Refusal> {
    invocations(argv, 0, vocabulary)
        .iter()
        .find_map(lint_call_refusal)
}

/// The `NX_SKIP_NX_CACHE=…` a call runs with: its own last assignment, else the inherited value; `None` when the cache stays on.
fn skip_cache_env<Source: BuildHasher>(
    call: &Invocation,
    inherited: &HashMap<String, String, Source>,
) -> Option<String> {
    let own = call
        .env
        .iter()
        .rfind(|writer| writer.starts_with("NX_SKIP_NX_CACHE="))
        .cloned();
    let effective = own.clone().or_else(|| {
        inherited
            .get("NX_SKIP_NX_CACHE")
            .map(|val| format!("NX_SKIP_NX_CACHE={val}"))
    })?;

    if !is_match(&SKIP_CACHE_ENV, &effective) {
        return None;
    }

    Some(own.unwrap_or_else(|| format!("{effective} in the environment")))
}

/// Whether every program `argv` runs, wrappers unwrapped, is a whole-project lint.
#[must_use]
pub fn is_only_lint(argv: &[String], vocabulary: Vocabulary) -> bool {
    let calls = invocations(argv, 0, vocabulary);

    !calls.is_empty() && calls.iter().all(|call| lint_call_refusal(call).is_some())
}

/// The subcommand of a `cargo` call, past any `+toolchain` and global flags.
fn cargo_subcommand(args: &[String]) -> Option<&str> {
    args.iter()
        .enumerate()
        .find(|(idx, word)| {
            let is_flag_value = idx
                .checked_sub(1)
                .and_then(|before| args.get(before))
                .is_some_and(|flag| CARGO_VALUE_FLAGS.contains(&flag.as_str()));

            !is_flag_value && !word.starts_with(['-', '+'])
        })
        .map(|(_, word)| word.as_str())
}

fn cargo_refusal(args: &[String]) -> Option<Refusal> {
    let sub = cargo_subcommand(args)?;
    let name = match sub {
        "test" | "t" => "test",
        "nextest" => "nextest",
        "clippy" => "clippy",
        _ => return None,
    };
    let flag = args
        .iter()
        .take_while(|word| *word != "--")
        .find(|word| *word == "--workspace" || *word == "--all")?;

    Some(Refusal {
        rule: Rule::CargoWorkspace,
        reason: format!("cargo {name} {flag} runs every package"),
        target: None,
    })
}

fn just_refusal(args: &[String], full_suite: &[String]) -> Option<Refusal> {
    if args
        .iter()
        .any(|word| JUST_IDLE_FLAGS.contains(&word.as_str()))
    {
        return None;
    }
    let recipe = args.iter().find(|word| full_suite.contains(word))?;

    Some(Refusal {
        rule: Rule::FullSuite,
        reason: format!("just {recipe} runs the full suite (check-scope.full-suite-recipes)"),
        target: None,
    })
}

fn call_refusal<Source: BuildHasher>(
    call: &Invocation,
    max_projects: usize,
    full_suite: Option<&[String]>,
    inherited: &HashMap<String, String, Source>,
) -> Option<Refusal> {
    let skip = call
        .args
        .iter()
        .find(|writer| is_match(&SKIP_CACHE, writer))
        .cloned()
        .or_else(|| skip_cache_env(call, inherited));

    if let Some(skip) = skip.filter(|text| !text.is_empty()) {
        return Some(Refusal {
            rule: Rule::SkipCache,
            reason: format!("{skip} turns off the nx cache, so every project runs again"),
            target: None,
        });
    }

    if call.program == "nx" {
        return nx_refusal(&call.args, max_projects);
    }

    if call.program == "cargo" {
        return full_suite.and_then(|_| cargo_refusal(&call.args));
    }

    if call.program == "just" {
        return full_suite.and_then(|recipes| just_refusal(&call.args, recipes));
    }

    if call.is_package_script {
        return (TEST_TARGETS.contains(&call.program.as_str()) && !test_scoped(&call.args))
            .then(|| unscoped_test(&format!("the {} script", call.program), &call.program));
    }

    if TEST_RUNNERS.contains(&call.program.as_str()) {
        return (!test_scoped(&call.args)).then(|| unscoped_test(&call.program, "test"));
    }

    None
}

/// Why `argv` is not scoped to the branch's changes, or `None` when it is.
///
/// `full_suite` names the `just` recipes that run everything; `None` lets the cargo and `just` full runs through. `inherited` is the environment the command starts with, read for `NX_SKIP_NX_CACHE`. Best effort: it reads common forms, not every shell construct.
#[must_use]
pub fn find_refusal<Source: BuildHasher>(
    (argv, vocabulary): (&[String], Vocabulary),
    max_projects: usize,
    full_suite: Option<&[String]>,
    inherited: &HashMap<String, String, Source>,
    lint_changed: bool,
) -> Option<Refusal> {
    invocations(argv, 0, vocabulary)
        .iter()
        .find_map(|call| call_refusal(call, max_projects, full_suite, inherited))
        .or_else(|| {
            lint_changed
                .then(|| find_lint_refusal(argv, vocabulary))
                .flatten()
        })
}

/// Why the command is unscoped and what to run instead; `headline` is the first line.
#[must_use]
pub fn refusal_message(headline: &str, refusal: &Refusal) -> String {
    let target = refusal.target.as_deref().unwrap_or("<target>");

    if refusal.rule == Rule::UnscopedLint {
        return [
            headline.to_owned(),
            format!("  {}.", refusal.reason),
            "CI runs the typed lint. Lint only the files the branch changed, without type information:"
                .to_owned(),
            "  overbridge check <repo> --changed --targets lint".to_owned(),
        ]
        .join("\n");
    }

    if matches!(refusal.rule, Rule::CargoWorkspace | Rule::FullSuite) {
        return [
            headline.to_owned(),
            format!("  {}.", refusal.reason),
            "CI runs the full suite. Scope the check to the packages the branch changed, such as:"
                .to_owned(),
            "  cargo test -p <package> [filter]".to_owned(),
            "  cargo clippy -p <package> --all-targets -- -D warnings".to_owned(),
            "  overbridge check <repo> --changed".to_owned(),
        ]
        .join("\n");
    }

    [
        headline.to_owned(),
        format!("  {}.", refusal.reason),
        "CI runs the full suite. Scope the check to the branch's changes, such as:".to_owned(),
        format!("  nx affected -t {target} --base=origin/<base>"),
        "  vitest run --changed origin/<base>".to_owned(),
        "  the same test command with --changed origin/<base> (after -- for a package script), --related <file>, --include <spec glob> or spec file paths".to_owned(),
        "origin/<base> is the PR's base branch (the stack base on a stacked layer, else the default branch). If the layer below is not pushed, use its local branch name.".to_owned(),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    #[rstest::rstest]
    #[case::dot(&["eslint", "."], true)]
    #[case::package_manager(&["pnpm", "eslint", "."], true)]
    #[case::bare(&["eslint", "--fix"], true)]
    #[case::folder(&["eslint", "apps/portal"], true)]
    #[case::glob(&["eslint", "src/**/*.ts"], true)]
    #[case::one_dir_among_files(&["eslint", "a.ts", "src"], true)]
    #[case::nx_short(&["nx", "lint", "portal"], true)]
    #[case::nx_run(&["nx", "run", "portal:lint:ci"], true)]
    #[case::nx_bare_task(&["nx", "portal:lint"], true)]
    #[case::nx_many(&["pnpm", "nx", "run-many", "-t", "lint", "-p", "a"], true)]
    #[case::nx_affected(&["nx", "affected", "-t", "lint", "--base=origin/main"], true)]
    #[case::nx_affected_colon(&["nx", "affected:lint"], true)]
    #[case::files(&["eslint", "--max-warnings", "0", "src/a.ts", "b.html"], false)]
    #[case::version(&["eslint", "--version"], false)]
    #[case::nx_build(&["nx", "run", "portal:build"], false)]
    #[case::nx_test(&["nx", "affected", "-t", "test"], false)]
    #[case::not_lint(&["cargo", "clippy"], false)]
    fn a_whole_project_lint_is_found(#[case] words: &[&str], #[case] refused: bool) {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

        assert_eq!(find_lint_refusal(&words, WORDS).is_some(), refused);
    }

    use pretty_assertions::assert_eq;

    use super::*;

    const CAP: usize = 5;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|writer| (*writer).to_owned()).collect()
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, val)| ((*key).to_owned(), (*val).to_owned()))
            .collect()
    }

    fn rule_of(words: &[&str]) -> Option<&'static str> {
        find_refusal(
            (&argv(words), WORDS),
            CAP,
            Some(&[]),
            &HashMap::new(),
            false,
        )
        .map(|res| res.rule.as_str())
    }

    fn sh(cmd: &str) -> Vec<&str> {
        vec!["sh", "-c", cmd]
    }

    #[test]
    fn narrow_paths_and_include_globs() {
        let paths = [
            ("src/app", true),
            ("./src/", true),
            ("src//", true),
            ("./", false),
            ("././", false),
            (".//", false),
            ("/", false),
            ("src", false),
        ];
        let globs = [
            ("./a.spec.ts", true),
            ("./src/app/**", true),
            ("src/*/app/**", false),
            ("src/a?/**", false),
            ("src/{a,b}/**", false),
            ("./**/*.spec.ts", false),
        ];

        for (word, expected) in paths {
            assert_eq!(is_narrow_path(word), expected, "{word}");
        }

        for (glob, expected) in globs {
            assert_eq!(is_narrow_include(glob), expected, "{glob}");
        }
    }

    #[test]
    fn nx_run_many_and_affected_rules() {
        let all = Some("run-many-all");
        let many = Some("run-many-too-many");
        let table: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["nx", "run-many", "-t", "lint"], all),
            (vec!["nx", "run-many", "-t", "lint", "--all"], all),
            (vec!["nx", "run-many", "-t", "lint", "-p", "*"], many),
            (
                vec!["nx", "run-many", "-t", "typecheck", "-p", "a,b,c,d,e,f"],
                many,
            ),
            (
                vec![
                    "nx",
                    "run-many",
                    "-t",
                    "typecheck",
                    "-p",
                    "a",
                    "b",
                    "c",
                    "d",
                    "e",
                    "f",
                    "--parallel=3",
                ],
                many,
            ),
            (
                vec![
                    "nx",
                    "run-many",
                    "-t",
                    "typecheck",
                    "--projects=a,b,c",
                    "-p=d,e,f",
                ],
                many,
            ),
            (
                vec!["nx", "run-many", "-t", "typecheck", "-p", "apps-*"],
                many,
            ),
            (
                vec!["nx", "run-many", "-t", "typecheck", "-p", "tag:scope:web"],
                many,
            ),
            (
                vec!["nx", "run-many", "-t", "typecheck", "-p", "a,b,c,d,e"],
                None,
            ),
            (
                vec!["nx", "run-many", "--target=lint", "--projects", "portal"],
                None,
            ),
            (
                vec!["nx", "affected", "-t", "test:unit", "--base=origin/main"],
                None,
            ),
            (
                vec!["nx", "affected", "-t", "lint", "--all"],
                Some("affected-all"),
            ),
            (vec!["nx", "affected:test", "--all"], Some("affected-all")),
        ];

        for (words, expected) in table {
            assert_eq!(rule_of(&words), expected, "{words:?}");
        }
    }

    #[test]
    fn unscoped_test_runs_by_argv() {
        let unscoped = Some("unscoped-test");
        let table: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["nx", "test", "portal"], unscoped),
            (vec!["nx", "run", "portal:test:unit"], unscoped),
            (vec!["nx", "run-many", "-t", "test", "-p", "a,b"], unscoped),
            (vec!["pnpm", "test"], unscoped),
            (vec!["pnpm", "run", "test:unit"], unscoped),
            (vec!["pnpm", "--filter", "portal", "test:unit"], unscoped),
            (vec!["npm", "test"], unscoped),
            (vec!["yarn", "test", "--", "--reporter=dot"], unscoped),
            (vec!["vitest", "run"], unscoped),
            (
                vec!["npx", "vitest", "run", "--root", "apps/portal"],
                unscoped,
            ),
            (vec!["jest"], unscoped),
            (vec!["bun", "run", "test"], unscoped),
            (
                vec!["nx", "run-many", "-t", "lint", "test", "-p", "a,b"],
                unscoped,
            ),
            (vec!["vitest", "run", "./"], unscoped),
            (vec!["nx", "test", "portal", "."], unscoped),
            (vec!["nx", "run", "@scope/portal:test"], unscoped),
            (vec!["nx", "test", "@scope/portal"], unscoped),
            (
                vec!["nx", "run-many", "-t", "test", "-p", "@scope/a", "@scope/b"],
                unscoped,
            ),
            (
                vec!["vitest", "run", "--config", "apps/portal/vitest.config.ts"],
                unscoped,
            ),
            (
                vec!["vitest", "run", "--config", "custom.test.ts"],
                unscoped,
            ),
            (
                vec!["nx", "run-many", "-t", "test", "-p", "apps/portal"],
                unscoped,
            ),
            (
                vec![
                    "nx",
                    "run-many",
                    "-t",
                    "test",
                    "--projects",
                    "apps/a",
                    "apps/b",
                ],
                unscoped,
            ),
            (vec!["nx", "test", "apps/portal"], unscoped),
            (vec!["nx", "run", "apps/portal:test"], unscoped),
            (
                vec!["nx", "test", "portal", "--changed", "origin/main"],
                None,
            ),
            (
                vec!["pnpm", "test:unit", "--", "--changed=origin/main"],
                None,
            ),
            (vec!["vitest", "run", "--changed", "origin/main"], None),
            (vec!["vitest", "related", "src/a.ts"], None),
            (vec!["vitest", "run", "--related", "src/a.ts"], None),
            (vec!["vitest", "run", "--run", "src/a.spec.ts"], None),
            (vec!["pnpm", "vitest", "run", "src/components/"], None),
            (
                vec!["nx", "run", "portal:test", "--testFile=src/a.spec.ts"],
                None,
            ),
            (vec!["jest", "--findRelatedTests", "src/a.ts"], None),
            (vec!["jest", "-o"], None),
            (vec!["jest", "--onlyChanged"], None),
            (vec!["jest", "--testPathPattern=src/a"], None),
            (
                vec!["vitest", "run", "--root", "apps/portal", "src/a.spec.ts"],
                None,
            ),
            (vec!["vitest", "--run", "src/feature/"], None),
            (
                vec!["nx", "test", "@scope/portal", "--", "src/a.spec.ts"],
                None,
            ),
        ];

        for (words, expected) in table {
            assert_eq!(rule_of(&words), expected, "{words:?}");
        }
    }

    #[test]
    fn skip_cache_rules() {
        let skip = Some("skip-cache");
        let table: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["pnpm", "lint"], None),
            (vec!["just", "test"], None),
            (vec!["bun", "test", "test/a.test.ts"], None),
            (vec!["bun", "test"], None),
            (vec!["nx", "run", "portal:build"], None),
            (vec!["true"], None),
            (vec![], None),
            (
                vec![
                    "nx",
                    "affected",
                    "-t",
                    "lint",
                    "--base=origin/main",
                    "--skip-nx-cache",
                ],
                skip,
            ),
            (vec!["nx", "run", "portal:lint", "--skipNxCache"], skip),
            (
                vec!["NX_SKIP_NX_CACHE=true", "nx", "run", "portal:lint"],
                skip,
            ),
            (
                vec!["nx", "run", "portal:lint", "--skip-nx-cache=false"],
                None,
            ),
            (vec!["NX_SKIP_NX_CACHE=0", "nx", "run", "a:lint"], None),
            (vec!["NX_SKIP_NX_CACHE=false", "nx", "run", "a:lint"], None),
            (
                sh("NX_SKIP_NX_CACHE=1 nx affected -t lint --base=origin/main"),
                skip,
            ),
            (
                vec!["nx", "run-many", "-t", "lint:ci", "--skip-nx-cache"],
                skip,
            ),
        ];

        for (words, expected) in table {
            assert_eq!(rule_of(&words), expected, "{words:?}");
        }
    }

    #[test]
    fn wrapped_commands_keep_their_rule() {
        let all = Some("run-many-all");
        let many = Some("run-many-too-many");
        let unscoped = Some("unscoped-test");
        let skip = Some("skip-cache");
        let table: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["npx", "nx", "run-many", "-t", "lint"], all),
            (vec!["npx", "--yes", "nx", "run-many", "-t", "lint"], all),
            (vec!["pnpm", "nx", "run-many", "-t", "lint"], all),
            (vec!["pnpm", "-w", "nx", "run-many", "-t", "lint"], all),
            (vec!["pnpm", "exec", "nx", "run-many", "-t", "lint"], all),
            (
                vec!["pnpm", "-C", "web", "exec", "nx", "run-many", "-t", "lint"],
                all,
            ),
            (vec!["pnpm", "dlx", "nx", "run-many", "-t", "lint"], all),
            (vec!["bunx", "nx", "run-many", "-t", "lint"], all),
            (vec!["yarn", "nx", "run-many", "-t", "lint"], all),
            (vec!["timeout", "900", "nx", "run-many", "-t", "lint"], all),
            (vec!["nice", "-n", "5", "nx", "run-many", "-t", "lint"], all),
            (vec!["time", "nx", "run-many", "-t", "lint"], all),
            (vec!["env", "-u", "CI", "nx", "run-many", "-t", "lint"], all),
            (sh("pnpm nx run-many -t typecheck"), all),
            (
                vec![
                    "bash",
                    "-lc",
                    "cd apps && npx nx run-many -t lint -p a,b,c,d,e,f",
                ],
                many,
            ),
            (
                vec![
                    "/bin/zsh",
                    "-c",
                    "FOO=1 pnpm exec nx run-many -t lint:ci --skip-nx-cache",
                ],
                skip,
            ),
            (
                vec!["env", "-i", "CI=1", "nx", "run-many", "-t", "lint"],
                all,
            ),
            (sh("pnpm lint; pnpm test"), unscoped),
            (sh("sh -c 'bash -c \"nx run-many -t lint\"'"), all),
            (sh("nx run-many -t lint > out.log 2>&1"), all),
            (
                sh("nx affected -t lint --base=origin/main && echo done"),
                None,
            ),
            (sh("sh -c 'nx run-many -t lint' > out.log"), all),
            (sh("echo $(nx run-many -t lint)"), all),
            (vec!["pnpm", "-w", "test"], unscoped),
            (vec!["pnpm", "exec", "vitest", "run"], unscoped),
            (vec!["yarn", "workspace", "portal", "test:unit"], unscoped),
            (
                vec!["npx", "nx", "affected", "-t", "lint", "--all"],
                Some("affected-all"),
            ),
            (
                vec![
                    "pnpm",
                    "--filter",
                    "web",
                    "exec",
                    "nx",
                    "run-many",
                    "-t",
                    "lint",
                    "-p",
                    "a,b,c,d,e,f",
                ],
                many,
            ),
            (
                vec![
                    "timeout",
                    "-s",
                    "KILL",
                    "900",
                    "nx",
                    "run",
                    "a:lint",
                    "--skip-nx-cache",
                ],
                skip,
            ),
        ];

        for (words, expected) in table {
            assert_eq!(rule_of(&words), expected, "{words:?}");
        }
    }

    #[test]
    fn include_globs() {
        let narrow: Vec<Vec<&str>> = vec![
            vec!["--include=libs/f/a.component.spec.ts"],
            vec!["--include", "libs/f/a.component.spec.ts"],
            vec!["--include=**/search-input.component.spec.ts"],
            vec!["--include=**/a.spec.ts", "--include=**/b.spec.ts"],
            vec!["--include=**/search-input.component.spec.tsx"],
            vec!["--include=**/{a,b}.spec.ts"],
            vec!["--include=libs/f/**"],
        ];
        let broad: Vec<Vec<&str>> = vec![
            vec!["--include=**/*.spec.ts"],
            vec!["--include", "**/*.spec.ts"],
            vec!["--include=**/*"],
            vec!["--include=**/{*,*}.test.ts"],
            vec!["--include=**/*.spec.tsx"],
            vec!["--include=**/*.{spec,test}.ts"],
            vec!["--include=**/*.spec.{ts,tsx}"],
            vec!["--include=**/*.component.spec.ts"],
            vec!["--include=src/**/*.spec.ts"],
            vec!["--include=!**/a.spec.ts"],
            vec!["--include=**/!(a).spec.ts"],
            vec!["--include=**/[a-z].spec.ts"],
            vec!["--include=**/*.spec.ts", "--include=**/a.spec.ts"],
            vec!["--include"],
            vec!["--include="],
            vec!["--include", "--watch"],
        ];

        for tail in narrow {
            let words: Vec<&str> = ["nx", "run", "frontier:test"]
                .into_iter()
                .chain(tail.iter().copied())
                .collect();
            assert_eq!(rule_of(&words), None, "{tail:?}");
        }

        for tail in broad {
            let words: Vec<&str> = ["nx", "run", "frontier:test"]
                .into_iter()
                .chain(tail.iter().copied())
                .collect();
            assert_eq!(rule_of(&words), Some("unscoped-test"), "{tail:?}");
        }

        assert_eq!(
            rule_of(&sh("nx run a:test --include=\"**/x.spec.ts\"")),
            None
        );
    }

    #[test]
    fn inherited_environment() {
        let lint = ["nx", "affected", "-t", "lint", "--base=origin/main"];
        let with = |lead: &[&str]| -> Vec<String> { argv(&[lead, &lint[..]].concat()) };
        let rule = |words: Vec<String>, inherited: &HashMap<String, String>| {
            find_refusal((&words, WORDS), CAP, Some(&[]), inherited, false)
                .map(|res| res.rule.as_str())
        };
        let on = env(&[("NX_SKIP_NX_CACHE", "true")]);
        let off = env(&[("NX_SKIP_NX_CACHE", "false")]);

        assert_eq!(rule(with(&[]), &on), Some("skip-cache"));
        assert_eq!(rule(with(&[]), &off), None);
        assert_eq!(rule(with(&[]), &HashMap::new()), None);
        assert_eq!(rule(with(&["env", "NX_SKIP_NX_CACHE=false"]), &on), None);
        assert_eq!(rule(with(&["NX_SKIP_NX_CACHE=0"]), &on), None);
        assert_eq!(
            rule(with(&["NX_SKIP_NX_CACHE=true"]), &off),
            Some("skip-cache")
        );
        assert_eq!(
            find_refusal((&with(&[]), WORDS), CAP, Some(&[]), &on, false).map(|res| res.reason),
            Some("NX_SKIP_NX_CACHE=true in the environment turns off the nx cache, so every project runs again".to_owned())
        );
    }

    #[test]
    fn refusals_carry_reason_and_target() {
        let cases: Vec<(Vec<&str>, usize, Refusal)> = vec![
            (
                vec!["nx", "run-many", "-t", "typecheck", "-p", "a,b,c,d,e,f"],
                5,
                Refusal {
                    rule: Rule::RunManyTooMany,
                    reason: "nx run-many -p lists 6 projects, over the cap of 5 (check-scope.max-projects)".to_owned(),
                    target: Some("typecheck".to_owned()),
                },
            ),
            (
                vec!["nx", "run-many", "-t", "lint", "-p", "*"],
                5,
                Refusal {
                    rule: Rule::RunManyTooMany,
                    reason: "nx run-many -p * is a pattern that can match any number of projects".to_owned(),
                    target: Some("lint".to_owned()),
                },
            ),
            (
                vec!["nx", "run-many"],
                5,
                Refusal {
                    rule: Rule::RunManyAll,
                    reason: "nx run-many with no -p/--projects runs every project".to_owned(),
                    target: Some("<target>".to_owned()),
                },
            ),
            (
                vec!["nx", "affected:test", "--all"],
                5,
                Refusal {
                    rule: Rule::AffectedAll,
                    reason: "nx affected --all runs every project".to_owned(),
                    target: Some("test".to_owned()),
                },
            ),
            (
                vec!["pnpm", "test"],
                5,
                Refusal {
                    rule: Rule::UnscopedTest,
                    reason: "the test script runs every test".to_owned(),
                    target: Some("test".to_owned()),
                },
            ),
            (
                vec!["npx", "vitest"],
                5,
                Refusal {
                    rule: Rule::UnscopedTest,
                    reason: "vitest runs every test".to_owned(),
                    target: Some("test".to_owned()),
                },
            ),
            (
                vec!["nx", "run-many", "-t", "test", "-p", "a,b"],
                5,
                Refusal {
                    rule: Rule::UnscopedTest,
                    reason: "nx run-many -t test runs every test".to_owned(),
                    target: Some("test".to_owned()),
                },
            ),
            (
                vec!["nx", "affected", "-t", "lint", "--skip-nx-cache"],
                5,
                Refusal {
                    rule: Rule::SkipCache,
                    reason: "--skip-nx-cache turns off the nx cache, so every project runs again".to_owned(),
                    target: None,
                },
            ),
        ];

        for (words, cap, expected) in cases {
            let got = find_refusal(
                (&argv(&words), WORDS),
                cap,
                Some(&[]),
                &HashMap::new(),
                false,
            );

            assert_eq!(got, Some(expected), "{words:?}");
        }

        assert_eq!(
            find_refusal(
                (
                    &argv(&["nx", "run-many", "-t", "lint", "-p", "a,b,c,d,e,f"]),
                    WORDS
                ),
                10,
                Some(&[]),
                &HashMap::new(),
                false
            ),
            None
        );
    }

    #[test]
    fn flag_values_forms() {
        let cases: Vec<(Vec<&str>, Option<Vec<&str>>)> = vec![
            (vec!["-t", "lint"], None),
            (
                vec!["-p", "a,b", "c", "--x", "d"],
                Some(vec!["a", "b", "c"]),
            ),
            (vec!["--projects=a, b ,,c"], Some(vec!["a", "b", "c"])),
            (vec!["-p="], Some(vec![])),
            (vec!["-p"], Some(vec![])),
            (vec!["-p", "a", "--projects=b,c"], Some(vec!["a", "b", "c"])),
        ];

        for (words, expected) in cases {
            let expected: Option<Vec<String>> =
                expected.map(|val| val.into_iter().map(str::to_owned).collect());
            assert_eq!(
                flag_values(&argv(&words), &PROJECTS_FLAG),
                expected,
                "{words:?}"
            );
        }

        assert_eq!(
            flag_values(&argv(&["--targets=a,b", "-t", "c"]), &TARGETS_FLAG),
            Some(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
        );
    }

    #[test]
    fn cargo_workspace_runs_and_full_suite_recipes() {
        let cargo = Some("cargo-workspace");
        let full = Some("full-suite");
        let recipes = argv(&["rs-test"]);
        let table: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["cargo", "test", "--workspace"], cargo),
            (vec!["cargo", "t", "--all"], cargo),
            (
                vec![
                    "cargo",
                    "+nightly",
                    "--color",
                    "always",
                    "clippy",
                    "--workspace",
                ],
                cargo,
            ),
            (
                vec!["cargo", "nextest", "run", "--workspace", "--locked"],
                cargo,
            ),
            (vec!["sh", "-c", "cargo test --workspace"], cargo),
            (vec!["cargo", "test", "-p", "ob-checkq", "scope"], None),
            (
                vec![
                    "cargo",
                    "clippy",
                    "-p",
                    "ob",
                    "--all-targets",
                    "--all-features",
                ],
                None,
            ),
            (vec!["cargo", "test", "-p", "ob", "--", "--workspace"], None),
            (vec!["cargo", "build", "--workspace"], None),
            (vec!["cargo", "fmt", "--all"], None),
            (vec!["just", "rs-test"], full),
            (vec!["just", "lint", "rs-test"], full),
            (vec!["just", "--show", "rs-test"], None),
            (vec!["just", "lint"], None),
        ];

        for (words, expected) in table {
            let got = find_refusal(
                (&argv(&words), WORDS),
                CAP,
                Some(&recipes),
                &HashMap::new(),
                false,
            )
            .map(|res| res.rule.as_str());

            assert_eq!(got, expected, "{words:?}");
        }

        assert_eq!(rule_of(&["just", "rs-test"]), None);
        let allowed = |words: &[&str]| {
            find_refusal((&argv(words), WORDS), CAP, None, &HashMap::new(), false)
                .map(|res| res.rule.as_str())
        };
        assert_eq!(allowed(&["cargo", "test", "--workspace"]), None);
        assert_eq!(allowed(&["just", "rs-test"]), None);
        assert_eq!(allowed(&["nx", "affected", "--all"]), Some("affected-all"));
    }

    #[test]
    fn cargo_message_gives_the_package_form() {
        let refusal = find_refusal(
            (&argv(&["cargo", "test", "--workspace"]), WORDS),
            CAP,
            Some(&[]),
            &HashMap::new(),
            false,
        )
        .expect("--workspace is refused");
        let message = refusal_message("h", &refusal);

        assert_eq!(
            message.lines().nth(1),
            Some("  cargo test --workspace runs every package.")
        );
        assert_eq!(
            message.lines().nth(3),
            Some("  cargo test -p <package> [filter]")
        );
    }

    #[test]
    fn message_text() {
        let refusal = find_refusal(
            (&argv(&["nx", "run-many", "-t", "typecheck"]), WORDS),
            CAP,
            Some(&[]),
            &HashMap::new(),
            false,
        );
        let refusal = refusal.expect("run-many without -p is refused");
        let expected = [
            "overbridge check refused: nx run-many -t typecheck",
            "  nx run-many with no -p/--projects runs every project.",
            "CI runs the full suite. Scope the check to the branch's changes, such as:",
            "  nx affected -t typecheck --base=origin/<base>",
            "  vitest run --changed origin/<base>",
            "  the same test command with --changed origin/<base> (after -- for a package script), --related <file>, --include <spec glob> or spec file paths",
            "origin/<base> is the PR's base branch (the stack base on a stacked layer, else the default branch). If the layer below is not pushed, use its local branch name.",
        ]
        .join("\n");

        assert_eq!(
            refusal_message(
                "overbridge check refused: nx run-many -t typecheck",
                &refusal
            ),
            expected
        );

        let bare = Refusal {
            rule: Rule::SkipCache,
            reason: "r".to_owned(),
            target: None,
        };
        assert_eq!(
            refusal_message("h", &bare).lines().nth(3),
            Some("  nx affected -t <target> --base=origin/<base>")
        );
    }
}
