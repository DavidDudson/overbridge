//! What a local check's icon says: the kind of the command and how much of the repo it covers.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    Test,
    Lint,
    Typecheck,
    Format,
    Build,
    Other,
    Changed,
    GraphBuild,
    PreCommit,
    Assertions,
    /// Too broad to run.
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckScope {
    Full,
    Partial,
    Single,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckIcon {
    pub kind: CheckKind,
    pub scope: CheckScope,
}

/// The modes of the `check` command, which take no command of their own.
const MODES: &[(&str, CheckKind)] = &[
    ("--changed", CheckKind::Changed),
    ("--graph-build", CheckKind::GraphBuild),
    ("--pre-commit", CheckKind::PreCommit),
    ("--assertions", CheckKind::Assertions),
];

/// Flags whose next word names one package or project.
const NAMES_ONE: &[&str] = &["-p", "--package", "--project", "--projects"];

/// Words that keep a run to what changed.
const NARROWS: &[&str] = &["--changed", "--related", "--since", "--base", "affected"];

/// Flags that widen a run to everything.
const WIDENS: &[&str] = &["--workspace", "--all"];

/// Programs no provider owns that run the whole repo when nothing narrows them.
const WHOLE_BY_DEFAULT: &[&str] = &["pytest"];

fn flag(word: &str) -> &str {
    word.split_once('=').map_or(word, |(name, _)| name)
}

fn is_file(word: &str) -> bool {
    word.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && matches!(
                ext,
                "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "nix"
            )
    })
}

/// The file a word names, without the test picked inside it.
fn file_of(word: &str) -> Option<&str> {
    let path = word.split_once("::").map_or(word, |(path, _)| path);

    (!path.starts_with('-') && !path.contains('*') && is_file(path)).then_some(path)
}

/// The command's words, past any leading `NAME=value`.
fn words(command: &str) -> Vec<&str> {
    command
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .skip_while(|word| !word.starts_with('-') && word.contains('='))
        .collect()
}

/// The icon's kind for a classified check; `None` draws as whatever mode runs it, else as other.
const fn drawn_as(kind: ob_shellview::CheckKind) -> Option<CheckKind> {
    use ob_shellview::CheckKind as Kind;

    match kind {
        Kind::Test | Kind::Visual => Some(CheckKind::Test),
        Kind::Lint | Kind::Deps => Some(CheckKind::Lint),
        Kind::Typecheck => Some(CheckKind::Typecheck),
        Kind::Format => Some(CheckKind::Format),
        Kind::Build => Some(CheckKind::Build),
        Kind::Budget | Kind::Docs | Kind::Codegen | Kind::Git | Kind::Other => None,
    }
}

/// What each flag that names a package or project was given.
fn named_parts<'a>(words: &'a [&str]) -> impl Iterator<Item = &'a str> {
    words
        .iter()
        .enumerate()
        .filter(|(_, word)| NAMES_ONE.contains(&flag(word)))
        .map(|(at, word)| match word.split_once('=') {
            Some((_, value)) => value,
            None => words.get(at.saturating_add(1)).copied().unwrap_or_default(),
        })
}

const fn word(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Refused => "Refused",
        CheckKind::Test => "Test",
        CheckKind::Lint => "Lint",
        CheckKind::Typecheck => "Typecheck",
        CheckKind::Format => "Format",
        CheckKind::Build => "Build",
        CheckKind::Other => "Other check",
        CheckKind::Changed => "Changed",
        CheckKind::GraphBuild => "Graph build",
        CheckKind::PreCommit => "Pre-commit",
        CheckKind::Assertions => "Assertions",
    }
}

/// The project an `nx` run names as a word.
fn nx_project<'a>(words: &[&'a str]) -> Option<&'a str> {
    match words {
        ["nx", "run-many", ..] => None,
        ["nx", "run", target, ..] => target.split(':').next(),
        ["nx", _, project, ..]
            if !project.starts_with('-')
                && (project.starts_with('@') || !project.contains(['/', '*'])) =>
        {
            Some(project)
        }
        _ => None,
    }
}

/// The scope of an `nx` run that names its project as a word.
fn nx_scope(words: &[&str]) -> Option<CheckScope> {
    match words {
        ["nx", "run-many", ..] => Some(CheckScope::Full),
        ["nx", "run", ..] => Some(CheckScope::Single),
        ["nx", _, project, ..]
            if !project.starts_with('-')
                && (project.starts_with('@') || !project.contains(['/', '*'])) =>
        {
            Some(CheckScope::Single)
        }
        _ => None,
    }
}

fn scope_of(words: &[&str], vocabulary: Vocabulary) -> CheckScope {
    let is_mode = |word: &&str| MODES.iter().any(|(mode, _)| mode == word);
    if words
        .iter()
        .any(|word| NARROWS.contains(&flag(word)) || is_mode(word))
    {
        return CheckScope::Partial;
    }
    if words.iter().any(|word| WIDENS.contains(word)) {
        return CheckScope::Full;
    }
    let several = |part: &str| part.contains([',', '*']) || part.starts_with("tag:");
    if named_parts(words).any(several) {
        return CheckScope::Partial;
    }
    let packages = named_parts(words).count();
    let files = words
        .iter()
        .skip(1)
        .filter_map(|word| file_of(word))
        .count();
    match (packages, files) {
        (1, _) | (0, 1) => return CheckScope::Single,
        (0, 0) => {}
        _ => return CheckScope::Partial,
    }
    if let Some(scope) = nx_scope(words) {
        return scope;
    }
    // A directory or a glob keeps the run to part of the repo, but not to a part it names.
    if words
        .iter()
        .skip(1)
        .any(|word| !word.starts_with('-') && word.contains(['/', '*']))
    {
        return CheckScope::Unknown;
    }
    match words {
        [program, ..]
            if WHOLE_BY_DEFAULT.contains(program) || vocabulary.runs_whole_repo(program) =>
        {
            CheckScope::Full
        }
        _ => CheckScope::Unknown,
    }
}

impl CheckIcon {
    /// Nothing was checked, so it has no scope.
    pub const REFUSED: Self = Self {
        kind: CheckKind::Refused,
        scope: CheckScope::Unknown,
    };

    #[must_use]
    pub fn of(command: &str, vocabulary: Vocabulary) -> Self {
        let words = words(command);
        // A command takes the icon of what it runs; a mode names it only when it runs nothing.
        let mode = || {
            MODES
                .iter()
                .find(|(mode, _)| words.contains(mode))
                .map(|(_, kind)| *kind)
        };

        Self {
            kind: drawn_as(ob_shellview::check_kind(command, &[], vocabulary))
                .or_else(mode)
                .unwrap_or(CheckKind::Other),
            scope: scope_of(&words, vocabulary),
        }
    }

    /// A short name for a command's check: its kind, the first package, project or file it
    /// names, and how many more.
    #[must_use]
    pub fn name(command: &str, vocabulary: Vocabulary) -> String {
        let words = words(command);
        let mut targets: Vec<&str> = named_parts(&words).collect();
        if targets.is_empty() {
            targets.extend(nx_project(&words));
        }
        if targets.is_empty() {
            targets = words
                .iter()
                .skip(1)
                .filter_map(|word| file_of(word))
                .filter_map(|path| path.rsplit('/').next())
                .collect();
        }
        targets.retain(|target| !target.is_empty());
        let kind = Self::of(command, vocabulary).kind;
        let kind = if kind == CheckKind::Other {
            words.iter().take(2).copied().collect::<Vec<_>>().join(" ")
        } else {
            word(kind).to_owned()
        };

        match targets.as_slice() {
            [] => kind,
            [one] => format!("{kind} {one}"),
            [one, rest @ ..] => format!("{kind} {one} +{}", rest.len()),
        }
    }

    /// A CI job's name says its kind, and nothing about how much it covers.
    #[must_use]
    pub fn of_job(name: &str, vocabulary: Vocabulary) -> Self {
        let spaced = name.to_ascii_lowercase().replace(['/', '(', ')'], " ");

        Self {
            scope: CheckScope::Unknown,
            kind: ob_shellview::kind_of_name(&spaced, vocabulary)
                .or_else(|| {
                    spaced
                        .contains("cargo check")
                        .then_some(ob_shellview::CheckKind::Typecheck)
                })
                .and_then(drawn_as)
                .unwrap_or(CheckKind::Other),
        }
    }

    /// For the tooltip.
    #[must_use]
    pub fn words(self) -> String {
        if self.kind == CheckKind::Refused {
            return "Refused: too broad to run".to_owned();
        }
        let kind = word(self.kind);
        let scope = match self.scope {
            CheckScope::Full => "full: the whole repo",
            CheckScope::Partial => "partial: what changed, and what depends on it",
            CheckScope::Single => "single: one package or file you named",
            CheckScope::Unknown => "scope not known: the command doesn't say",
        };

        format!("{kind}, {scope}")
    }
}
use ob_shellview::Vocabulary;

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_ci_job_name_is_read_as_a_kind_with_no_scope() {
        let cases = [
            ("rust / test", CheckKind::Test),
            ("Lint", CheckKind::Lint),
            ("rust/clippy", CheckKind::Lint),
            ("rust (clippy)", CheckKind::Lint),
            ("tsc", CheckKind::Typecheck),
            ("build (ubuntu-latest)", CheckKind::Build),
            ("ci-ok", CheckKind::Other),
        ];

        for (name, kind) in cases {
            let scope = CheckScope::Unknown;
            assert_eq!(
                CheckIcon::of_job(name, WORDS),
                CheckIcon { kind, scope },
                "{name}"
            );
        }
    }

    #[test]
    fn a_command_is_named_by_its_kind_and_target() {
        let cases = [
            ("cargo test -p ob-gui", "Test ob-gui"),
            ("RUST_LOG=x cargo clippy --package=ob-gui", "Lint ob-gui"),
            ("vitest run src/a/date.spec.ts", "Test date.spec.ts"),
            ("nx test web", "Test web"),
            ("nx run web:test", "Test web"),
            ("nx test @acme/web", "Test @acme/web"),
            ("cargo test -p ob-gui -p ob-cli", "Test ob-gui +1"),
            ("cargo test --workspace", "Test"),
            ("just rust-budget", "just rust-budget"),
        ];

        for (command, name) in cases {
            assert_eq!(CheckIcon::name(command, WORDS), name, "{command}");
        }
    }

    #[test]
    fn a_refused_run_says_only_why_nothing_was_checked() {
        assert_eq!(CheckIcon::REFUSED.words(), "Refused: too broad to run");
    }

    #[test]
    fn a_command_is_read_as_its_kind_and_scope() {
        use CheckKind::{
            Assertions, Build, Changed, Format, GraphBuild, Lint, Other, PreCommit, Test, Typecheck,
        };
        use CheckScope::{Full, Partial, Single, Unknown};

        let cases = [
            ("cargo test", Test, Full),
            ("cargo test -p webhooks", Test, Single),
            ("cargo test -p ob-format -p ob-lint", Test, Partial),
            ("cargo test --workspace", Test, Full),
            ("vitest run --changed origin/main", Test, Partial),
            ("vitest run src/retry.spec.ts", Test, Single),
            ("nx affected -t test --base=origin/main", Test, Partial),
            ("nx test web", Test, Single),
            ("nx run web:lint", Lint, Single),
            ("just rs-test", Test, Unknown),
            ("nx run-many -t test", Test, Full),
            ("nx run-many -t test,lint -p web", Test, Single),
            ("nx run-many -t test --projects=apps/*", Test, Partial),
            ("nx test @acme/web", Test, Single),
            ("cargo test -p ob --features a,b", Test, Single),
            ("nx format:check --base=origin/main", Format, Partial),
            ("nx run-many -t test -p web,api", Test, Partial),
            ("pytest tests/test_x.py::test_retry", Test, Single),
            ("vitest run src/retry", Test, Unknown),
            ("just gui-test", Test, Unknown),
            (
                "cargo clippy -p ob --all-targets -- -D warnings",
                Lint,
                Single,
            ),
            ("just lint", Lint, Unknown),
            ("cargo check", Typecheck, Full),
            ("tsc --noEmit", Typecheck, Full),
            ("cargo fmt --check", Format, Full),
            ("rustfmt retry.rs", Format, Single),
            ("RUSTFLAGS=-Dwarnings cargo build", Build, Full),
            ("cargo xtask arch", Other, Full),
            ("just rust-budget", Other, Unknown),
            ("./scripts/anything.sh", Other, Unknown),
            ("overbridge check app --changed", Changed, Partial),
            (
                "overbridge check app --graph-build web",
                GraphBuild,
                Partial,
            ),
            ("overbridge check app --pre-commit", PreCommit, Partial),
            ("overbridge check app --assertions", Assertions, Partial),
        ];

        for (command, kind, scope) in cases {
            assert_eq!(
                CheckIcon::of(command, WORDS),
                CheckIcon { kind, scope },
                "{command}"
            );
        }
    }
}
