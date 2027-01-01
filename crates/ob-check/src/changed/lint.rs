//! `check --changed` under `check-scope.lint: changed`: the changed files grouped by the nearest `ESLint` config, each
//! group linted by one script run with that config and no type information.

use ob_shellview::Vocabulary;
use std::collections::BTreeMap;
use std::path::Path;

use ob_checkq::scope::is_only_lint;
use ob_shellview::{invocations, split_command};
use serde_json::Value;

/// The script each group runs.
pub(crate) const SCRIPT: &str = include_str!("eslint_changed.mjs");

const CONFIGS: [&str; 6] = [
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "eslint.config.mts",
    "eslint.config.cts",
];

/// The changed files under one `ESLint` config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LintGroup {
    /// The config's folder from the repo root, `.` at the root.
    pub(crate) dir: String,
    /// The files, from `dir`.
    pub(crate) files: Vec<String>,
}

/// Whether local lint covers only changed files: `check-scope.lint`, which defaults to `changed` from the next major release.
pub(crate) fn changed_only(config: &Value, next_major: bool) -> bool {
    config
        .pointer("/checkScope/lint")
        .and_then(Value::as_str)
        .map_or(next_major, |lint| lint == "changed")
}

const EXTENSIONS: [&str; 11] = [
    "astro", "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "vue", "svelte",
];

/// Without Nx, whether changed-only lint replaces a whole-project `commands.lint`, or fills in for a missing one in a
/// repo with a root `ESLint` config.
pub(crate) fn replaces_lint(
    command: Option<&String>,
    root_config: bool,
    vocabulary: Vocabulary,
) -> bool {
    let Some(command) = command else {
        return root_config;
    };

    split_command(command).is_ok_and(|segments| {
        !segments.is_empty() && segments.iter().all(|words| is_only_lint(words, vocabulary))
    })
}

/// Whether an Nx project's `lint` target, from `nx show project --json`, is an `ESLint` run the script stands in for.
pub(crate) fn runs_eslint(project: &str, vocabulary: Vocabulary) -> bool {
    let parsed: Option<Value> = project
        .find('{')
        .zip(project.rfind('}'))
        .and_then(|(start, end)| project.get(start..=end))
        .and_then(|json| serde_json::from_str(json).ok());
    let Some(target) = parsed
        .as_ref()
        .and_then(|json| json.pointer("/targets/lint"))
    else {
        return false;
    };

    match target.get("executor").and_then(Value::as_str) {
        Some("nx:run-commands") => target
            .pointer("/options/command")
            .and_then(Value::as_str)
            .is_some_and(|command| is_eslint_command(command, vocabulary)),
        Some(executor) => executor.contains("eslint") || executor == "@nx/linter:lint",
        None => false,
    }
}

fn is_eslint_command(command: &str, vocabulary: Vocabulary) -> bool {
    split_command(command).is_ok_and(|segments| {
        !segments.is_empty()
            && segments.iter().all(|words| {
                let calls = invocations(words, 0, vocabulary);

                !calls.is_empty() && calls.iter().all(|call| call.program == "eslint")
            })
    })
}

/// Whether the repo root holds a flat `ESLint` config.
pub(crate) fn root_config(is_file: &dyn Fn(&str) -> bool) -> bool {
    CONFIGS.iter().any(|name| is_file(name))
}

/// Each existing file of `changed` under the nearest folder that holds an `ESLint` config, and the source files
/// under none.
pub(crate) fn group(
    changed: &[String],
    is_file: &dyn Fn(&str) -> bool,
) -> (Vec<LintGroup>, Vec<String>) {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut orphans = Vec::new();

    for file in changed.iter().filter(|file| is_file(file)) {
        let found = Path::new(file).ancestors().skip(1).find(|dir| {
            CONFIGS
                .iter()
                .any(|name| is_file(&dir.join(name).to_string_lossy()))
        });
        let Some((dir, rest)) =
            found.zip(found.and_then(|dir| Path::new(file).strip_prefix(dir).ok()))
        else {
            if Path::new(file)
                .extension()
                .is_some_and(|ext| EXTENSIONS.iter().any(|known| ext == *known))
            {
                orphans.push(file.clone());
            }
            continue;
        };
        let dir = match dir.to_string_lossy() {
            root if root.is_empty() => ".".to_owned(),
            other => other.into_owned(),
        };

        groups
            .entry(dir)
            .or_default()
            .push(rest.to_string_lossy().into_owned());
    }

    let groups = groups
        .into_iter()
        .map(|(dir, files)| LintGroup { dir, files })
        .collect();

    (groups, orphans)
}

#[cfg(test)]
mod tests {
    const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use rstest::rstest;
    use serde_json::json;

    use super::{LintGroup, changed_only, group, replaces_lint, runs_eslint};

    #[rstest]
    #[case::unset_with_config(None, true, true)]
    #[case::unset_without_config(None, false, false)]
    #[case::whole_project(Some("eslint ."), false, true)]
    #[case::two_whole_projects(Some("eslint . && nx lint web"), false, true)]
    #[case::named_file(Some("eslint src/a.ts"), true, false)]
    #[case::another_linter(Some("ruff check"), true, false)]
    #[case::compound(Some("eslint . && prettier --check ."), true, false)]
    #[case::wrapped_compound(Some("sh -c 'eslint . && prettier --check .'"), true, false)]
    fn changed_lint_replaces_only_a_whole_project_lint(
        #[case] command: Option<&str>,
        #[case] root_config: bool,
        #[case] want: bool,
    ) {
        let command = command.map(str::to_owned);

        assert_eq!(replaces_lint(command.as_ref(), root_config, WORDS), want);
    }

    #[rstest]
    #[case::executor(r#"{"targets":{"lint":{"executor":"@nx/eslint:lint"}}}"#, true)]
    #[case::inferred(
        r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"eslint ."}}}}"#,
        true
    )]
    #[case::paths(
        r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"eslint src"}}}}"#,
        true
    )]
    #[case::clippy(r#"{"targets":{"lint":{"executor":"nx:run-commands","options":{"command":"cargo clippy"}}}}"#, false)]
    #[case::unreadable("boom", false)]
    fn only_an_eslint_target_is_replaced(#[case] project: &str, #[case] want: bool) {
        assert_eq!(runs_eslint(project, WORDS), want);
    }

    #[test]
    fn source_files_under_no_config_are_reported() {
        let present = ["src/a.ts", "README.md"];
        let changed = ["src/a.ts", "README.md"].map(str::to_owned);

        let got = group(&changed, &|path| present.contains(&path));

        assert_eq!(got, (Vec::new(), vec!["src/a.ts".to_owned()]));
    }

    #[rstest]
    #[case::unset_today(json!({}), false, false)]
    #[case::unset_next_major(json!({}), true, true)]
    #[case::opted_in(json!({"checkScope": {"lint": "changed"}}), false, true)]
    #[case::opted_out(json!({"checkScope": {"lint": "project"}}), true, false)]
    fn the_setting_beats_the_release_default(
        #[case] config: serde_json::Value,
        #[case] next_major: bool,
        #[case] want: bool,
    ) {
        assert_eq!(changed_only(&config, next_major), want);
    }

    #[test]
    fn files_group_under_the_nearest_config_and_deleted_ones_drop() {
        let present = [
            "eslint.config.mjs",
            "apps/web/eslint.config.ts",
            "apps/web/src/a.ts",
            "tools/b.js",
        ];
        let changed =
            ["apps/web/src/a.ts", "tools/b.js", "apps/web/src/gone.ts"].map(str::to_owned);

        let got = group(&changed, &|path| present.contains(&path));

        let want = [(".", "tools/b.js"), ("apps/web", "src/a.ts")].map(|(dir, file)| LintGroup {
            dir: dir.to_owned(),
            files: vec![file.to_owned()],
        });
        assert_eq!(got, (want.to_vec(), Vec::new()));
    }
}
