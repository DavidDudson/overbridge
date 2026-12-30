//! `check --changed` under `check-scope.lint: changed`: the changed files grouped by the nearest `ESLint` config, each
//! group linted by one script run with that config and no type information.

use std::collections::BTreeMap;
use std::path::Path;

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

/// Each existing file of `changed` under the nearest folder that holds an `ESLint` config; a file under none is left out.
pub(crate) fn group(changed: &[String], is_file: &dyn Fn(&str) -> bool) -> Vec<LintGroup> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for file in changed.iter().filter(|file| is_file(file)) {
        let found = Path::new(file).ancestors().skip(1).find(|dir| {
            CONFIGS
                .iter()
                .any(|name| is_file(&dir.join(name).to_string_lossy()))
        });
        let Some((dir, rest)) =
            found.zip(found.and_then(|dir| Path::new(file).strip_prefix(dir).ok()))
        else {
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

    groups
        .into_iter()
        .map(|(dir, files)| LintGroup { dir, files })
        .collect()
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::{LintGroup, changed_only, group};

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
        assert_eq!(got, want);
    }
}
