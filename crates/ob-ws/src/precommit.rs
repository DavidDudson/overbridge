//! What replaces a repo's pre-commit hook on an agent's commit: the run a recognised hook stands for, from its text and
//! the installed lint-staged version.

use std::path::{Component, Path, PathBuf};

use ob_provider::{GeneratedHook, Registry, StagedRunner};

/// Trimmed stdout; none when git fails.
pub type Git<'run> = &'run dyn Fn(&Path, &[&str]) -> Option<String>;

/// Like `path.resolve`: normalised without touching the disk.
pub(crate) fn resolve(base: &Path, part: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for component in base.join(part).components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// Placeholder in a replacement for the ref the branch is compared with.
const BASE_TOKEN: &str = "{base}";

/// Runs a generating framework's tools over the branch, through the interpreter when the hook names one.
fn framework_run(framework: &GeneratedHook, interpreter: Option<&str>) -> String {
    let program = interpreter.map_or_else(
        || framework.program.to_owned(),
        |name| format!("{name} -m{}", framework.module),
    );

    format!("{program} {}", framework.run_args)
}

/// The interpreter a framework hook runs its module with: the first value after its interpreter key.
fn interpreter_of<'text>(framework: &GeneratedHook, text: &'text str) -> Option<&'text str> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix(framework.interpreter_key))?;
    let value = value.strip_prefix(['\'', '"']).unwrap_or(value);
    let end = value
        .find(|ch: char| ch == '\'' || ch == '"' || ch.is_whitespace())
        .unwrap_or(value.len());

    value.get(..end).filter(|name| !name.is_empty())
}

fn version_at_least(version: &str, min: &[u64; 3]) -> bool {
    let parsed: Vec<Option<u64>> = version
        .split(['.', '+', '-'])
        .take(3)
        .map(|part| {
            if part.is_empty() {
                Some(0)
            } else {
                part.parse().ok()
            }
        })
        .collect();

    if parsed.len() < 3 || parsed.iter().any(Option::is_none) {
        return false;
    }
    let parts: Vec<u64> = parsed.into_iter().flatten().collect();

    parts
        .iter()
        .zip(min)
        .find(|(have, want)| have != want)
        .is_none_or(|(have, want)| have > want)
}

/// A line that only sets the script up: shebang, comment, blank, sourcing a framework's setup script or `set -e`.
fn setup_line(providers: Registry, line: &str) -> bool {
    if line.is_empty() || line.starts_with('#') {
        return true;
    }

    if let Some(rest) = line.strip_prefix('.')
        && rest.starts_with(char::is_whitespace)
    {
        let unquoted = rest.strip_suffix(['"', '\'']).unwrap_or(rest);

        if providers
            .hook_frameworks()
            .flat_map(|framework| framework.setup_scripts)
            .any(|script| unquoted.ends_with(script))
        {
            return true;
        }
    }

    line.strip_prefix("set")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|flags| {
            !flags.is_empty() && flags.bytes().all(|byte| byte.is_ascii_lowercase())
        })
}

/// `program` with no flags of its own, through any package runner.
fn staged_line(program: &str, line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();

    match words.as_slice() {
        [.., last] if *last == program => {}
        _ => return false,
    }
    let runner = words
        .get(..words.len().saturating_sub(1))
        .unwrap_or_default();

    match runner {
        [] => true,
        [one] => matches!(*one, "npx" | "bunx" | "pnpx" | "pnpm" | "yarn" | "bun"),
        [first, second] => {
            (matches!(*first, "npx" | "bunx" | "pnpx")
                && matches!(*second, "--no" | "--no-install"))
                || (matches!(*first, "pnpm" | "yarn" | "bun" | "npm")
                    && matches!(*second, "exec" | "run"))
        }
        [first, second, third] => {
            *first == "npm" && matches!(*second, "exec" | "run") && *third == "--"
        }
        _ => false,
    }
}

/// Recognises only hooks a generating framework wrote and ones that only run a staged-file tool that can run over
/// the branch. `installed` is that tool's installed version.
fn detect_run(
    providers: Registry,
    hook: &str,
    installed: &dyn Fn(&StagedRunner) -> Option<String>,
) -> Option<String> {
    if let Some(framework) = providers
        .hook_frameworks()
        .filter_map(|framework| framework.generated.as_ref())
        .find(|framework| hook.contains(framework.mark))
    {
        return Some(framework_run(framework, interpreter_of(framework, hook)));
    }

    let lines: Vec<&str> = hook
        .lines()
        .map(str::trim)
        .filter(|line| !setup_line(providers, line))
        .collect();

    providers
        .hook_frameworks()
        .filter_map(|framework| framework.staged.as_ref())
        .find(|tool| {
            !lines.is_empty()
                && lines.iter().all(|line| staged_line(tool.program, line))
                && installed(tool)
                    .is_some_and(|version| version_at_least(&version, &tool.min_version))
        })
        .map(|tool| tool.run.to_owned())
}

/// `{base}` unfilled; none when the commit runs the hook: no hook, `skip` false or nothing replaces it.
fn replacement_of(
    providers: Registry,
    skip: bool,
    run: Option<&str>,
    hook: Option<&str>,
    installed: &dyn Fn(&StagedRunner) -> Option<String>,
) -> Option<String> {
    let text = hook.filter(|_| skip)?;

    run.map(str::to_owned)
        .or_else(|| detect_run(providers, text, installed))
}

#[must_use]
pub fn with_base(run: &str, base: &str) -> String {
    run.replace(BASE_TOKEN, base)
}

/// The repo's own hooks folder: `core.hooksPath` (relative to the worktree top), else `hooks` in the common git dir.
pub(crate) fn repo_hooks_dir(cwd: &Path, git: Git<'_>) -> Option<PathBuf> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"])
        .filter(|text| !text.is_empty())
        .map_or_else(|| cwd.to_path_buf(), PathBuf::from);

    if let Some(configured) =
        git(cwd, &["config", "--path", "core.hooksPath"]).filter(|text| !text.is_empty())
    {
        return Some(resolve(&top, Path::new(&configured)));
    }
    let common = git(cwd, &["rev-parse", "--git-common-dir"]).filter(|text| !text.is_empty())?;

    Some(resolve(cwd, &Path::new(&common).join("hooks")))
}

pub(crate) fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

/// The script holding the hook's commands: in the folder above the hooks folder when that only forwards.
fn hook_source(providers: Registry, hooks: &Path, hook: &str) -> Option<String> {
    let forwards = providers
        .hook_frameworks()
        .filter_map(|framework| framework.shim)
        .any(|shim| {
            hooks.file_name().is_some_and(|name| name == shim.dir)
                && hooks.join(shim.marker).exists()
        });
    let path = if forwards {
        hooks.parent()?.join(hook)
    } else {
        hooks.join(hook)
    };

    std::fs::read_to_string(path).ok()
}

fn installed_version(worktree: &Path, tool: &StagedRunner) -> Option<String> {
    let text = std::fs::read_to_string(worktree.join(tool.manifest)).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;

    manifest
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// What replaces the repo's pre-commit hook (`{base}` unfilled); none when commits run the hook.
pub fn pre_commit_replacement(
    providers: Registry,
    worktree: &Path,
    skip: bool,
    run: Option<&str>,
    git: Git<'_>,
) -> Option<String> {
    let hooks = repo_hooks_dir(worktree, git)?;

    if !runnable(&hooks.join("pre-commit")) {
        return run.filter(|_| skip).map(str::to_owned);
    }

    replacement_of(
        providers,
        skip,
        run,
        hook_source(providers, &hooks, "pre-commit").as_deref(),
        &|tool| installed_version(worktree, tool),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const PROVIDERS: Registry = ob_provider::registry![ob_provider_git_hooks::PROVIDER];

    fn detected(hook: &str, installed: Option<&str>) -> Option<String> {
        detect_run(PROVIDERS, hook, &|_| installed.map(str::to_owned))
    }

    #[rstest]
    #[case::configured_run_needs_no_hook(true, Some("make lint"), Some("make lint"))]
    #[case::nothing_configured(true, None, None)]
    #[case::skip_off(false, Some("make lint"), None)]
    fn a_repo_without_a_pre_commit_hook_runs_only_what_it_configures(
        #[case] skip: bool,
        #[case] run: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        let dir = tempfile::tempdir().expect("tmp");
        let git = |_: &Path, args: &[&str]| {
            args.contains(&"--git-common-dir")
                .then(|| dir.path().display().to_string())
        };

        assert_eq!(
            pre_commit_replacement(PROVIDERS, dir.path(), skip, run, &git).as_deref(),
            want
        );
    }

    #[rstest]
    #[case("12.5.0", true)]
    #[case("12.4.9", false)]
    #[case("13.0.0", true)]
    #[case("12.5.1-beta.1", true)]
    #[case("12.5", false)]
    #[case("x.5.0", false)]
    fn lint_staged_needs_diff_support(#[case] version: &str, #[case] want: bool) {
        assert_eq!(version_at_least(version, &[12, 5, 0]), want);
    }

    #[rstest]
    #[case(
        "#!/bin/sh\n. \"$(dirname \"$0\")/_/husky.sh\"\n\nnpx lint-staged\n",
        Some("lint-staged --diff={base}...HEAD")
    )]
    #[case(
        "#!/bin/sh\nset -e\nbunx --no-install lint-staged\n",
        Some("lint-staged --diff={base}...HEAD")
    )]
    #[case("pnpm exec lint-staged\n", Some("lint-staged --diff={base}...HEAD"))]
    #[case("npm run -- lint-staged\n", Some("lint-staged --diff={base}...HEAD"))]
    #[case("lint-staged\n", Some("lint-staged --diff={base}...HEAD"))]
    #[case("npx lint-staged --quiet\n", None)]
    #[case("npx lint-staged\nnpm test\n", None)]
    #[case("#!/bin/sh\n", None)]
    fn a_lint_staged_only_hook_is_recognised(#[case] hook: &str, #[case] want: Option<&str>) {
        assert_eq!(detected(hook, Some("13.1.0")).as_deref(), want);
    }

    #[test]
    fn lint_staged_without_diff_support_is_not_a_replacement() {
        assert_eq!(detected("npx lint-staged\n", Some("12.4.0")), None);
        assert_eq!(detected("npx lint-staged\n", None), None);
    }

    #[rstest]
    #[case(
        "# File generated by pre-commit: https://pre-commit.com\nINSTALL_PYTHON=/usr/bin/python3\n",
        "/usr/bin/python3 -mpre_commit run --from-ref {base} --to-ref HEAD"
    )]
    #[case(
        "# File generated by pre-commit: https://pre-commit.com\nINSTALL_PYTHON='py 3'\n",
        "py -mpre_commit run --from-ref {base} --to-ref HEAD"
    )]
    #[case(
        "# File generated by pre-commit: https://pre-commit.com\n",
        "pre-commit run --from-ref {base} --to-ref HEAD"
    )]
    fn the_pre_commit_framework_runs_over_the_branch(#[case] hook: &str, #[case] want: &str) {
        assert_eq!(detected(hook, None).as_deref(), Some(want));
    }

    #[test]
    fn the_hook_is_kept_without_a_hook_or_with_skip_off_and_a_configured_run_wins() {
        assert_eq!(
            replacement_of(PROVIDERS, true, Some("make lint"), None, &|_| None),
            None
        );
        assert_eq!(
            replacement_of(
                PROVIDERS,
                false,
                Some("make lint"),
                Some("anything"),
                &|_| None
            ),
            None
        );
        assert_eq!(
            replacement_of(
                PROVIDERS,
                true,
                Some("make lint"),
                Some("anything"),
                &|_| None
            )
            .as_deref(),
            Some("make lint")
        );
        assert_eq!(
            replacement_of(PROVIDERS, true, None, Some("anything"), &|_| None),
            None
        );
    }

    #[test]
    fn the_base_fills_every_placeholder() {
        assert_eq!(
            with_base("a {base} b {base}", "origin/main"),
            "a origin/main b origin/main"
        );
    }
}
