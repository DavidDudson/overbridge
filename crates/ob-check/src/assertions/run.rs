//! `overbridge check --assertions`: the gate over the worktree's changes since it left the base, new untracked files included.

use ob_diff::{FileDiff, parse_diff};

use super::patterns::Patterns;
use super::{added_file, exit_code_for, find_problems, render_findings};

/// `check-assertions.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateMode {
    Fail,
    Warn,
    Off,
}

/// What the run reads from the config and the command line.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) base: String,
    pub(crate) mode: GateMode,
    pub(crate) helpers: Vec<String>,
}

/// The gate's reads of the worktree.
pub(crate) trait Deps {
    /// Run git in the worktree: its stdout, or none when it fails.
    fn git(&self, args: &[&str]) -> Option<String>;
    /// A file of the worktree by path.
    fn read_file(&self, path: &str) -> Option<String>;
    /// One line for stderr.
    fn log(&self, line: &str);
}

/// The gate's own failure is not a finding: only mode `fail` turns it into a failed run.
fn broken(deps: &dyn Deps, settings: &Settings, why: &str) -> i32 {
    deps.log(&format!("overbridge check --assertions: {why}"));

    i32::from(settings.mode == GateMode::Fail)
}

/// The files the diff changed plus the untracked code files, each as an added file.
fn changed_files(
    deps: &dyn Deps,
    patterns: &Patterns,
    diff: &str,
    untracked: &str,
) -> Option<Vec<FileDiff>> {
    let mut files = parse_diff(diff).ok()?;

    for path in untracked
        .split('\n')
        .filter(|path| patterns.is_test_file(path) || patterns.is_code_file(path))
    {
        if let Some(text) = deps.read_file(path) {
            files.push(added_file(path, &text));
        }
    }

    Some(files)
}

/// `overbridge check --assertions`. Returns the exit code.
pub(crate) fn run_assertions(settings: &Settings, deps: &dyn Deps) -> i32 {
    if settings.mode == GateMode::Off {
        return 0;
    }
    let Some(merge_base) = deps
        .git(&["merge-base", settings.base.as_str(), "HEAD"])
        .map(|out| out.trim().to_owned())
        .filter(|out| !out.is_empty())
    else {
        return broken(
            deps,
            settings,
            &format!("could not find where this branch left {}", settings.base),
        );
    };
    let Some(diff) = deps.git(&["diff", "-U0", "--no-color", "-M", &merge_base]) else {
        return broken(
            deps,
            settings,
            &format!("git diff against {merge_base} failed"),
        );
    };
    let Some(untracked) = deps.git(&["ls-files", "--others", "--exclude-standard"]) else {
        return broken(deps, settings, "git ls-files failed");
    };
    let Ok(patterns) = Patterns::new(&settings.helpers) else {
        return broken(deps, settings, "its patterns did not compile");
    };
    let Some(files) = changed_files(deps, &patterns, &diff, &untracked) else {
        return broken(deps, settings, "could not read the diff");
    };
    let read = |path: &str| {
        patterns
            .is_test_file(path)
            .then(|| deps.read_file(path))
            .flatten()
    };
    let Ok(findings) = find_problems(&files, &settings.helpers, &read) else {
        return broken(deps, settings, "its patterns did not compile");
    };

    deps.log(&render_findings(&findings, settings.mode));

    exit_code_for(&findings, settings.mode)
}
