//! Reads `cargo tree --prefix none --format "{p}"` output.

use std::collections::BTreeSet;

/// The crates of a dependency tree, workspace members left out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TreeFacts {
    /// `name vX.Y.Z` entries, each once.
    pub(crate) crates: BTreeSet<String>,
    /// Names of those that are proc-macro crates.
    pub(crate) proc_macros: BTreeSet<String>,
}

/// Fold the lines of one `cargo tree` run. A line is `name vX.Y.Z` plus optional
/// ` (proc-macro)`, ` (/abs/path)` (a workspace member or path dependency) and ` (*)`
/// (a repeat); blank lines and the `[dev-dependencies]`-style headers are skipped.
pub(crate) fn parse_tree(text: &str) -> TreeFacts {
    let mut facts = TreeFacts::default();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.contains(" (/") {
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(name), Some(version)) = (words.next(), words.next()) else {
            continue;
        };
        if !version.starts_with('v') {
            continue;
        }
        facts.crates.insert(format!("{name} {version}"));
        if line.contains("(proc-macro)") {
            facts.proc_macros.insert(name.to_owned());
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const TREE: &str = "\
ob-cli v0.0.0 (/repo/crates/ob-cli)
serde v1.0.228
serde_derive v1.0.228 (proc-macro)
serde v1.0.228 (*)
thiserror v2.0.17
thiserror-impl v2.0.17 (proc-macro)
syn v2.0.110
syn v1.0.109

[dev-dependencies]
rstest v0.29.0
rstest_macros v0.29.0 (proc-macro) (*)
";

    #[test]
    fn counts_unique_name_version_pairs_outside_the_workspace() {
        let facts = parse_tree(TREE);
        let got: Vec<&str> = facts.crates.iter().map(String::as_str).collect();
        assert_eq!(
            got,
            vec![
                "rstest v0.29.0",
                "rstest_macros v0.29.0",
                "serde v1.0.228",
                "serde_derive v1.0.228",
                "syn v1.0.109",
                "syn v2.0.110",
                "thiserror v2.0.17",
                "thiserror-impl v2.0.17",
            ]
        );
    }

    #[test]
    fn lists_proc_macro_crates_by_name() {
        let got: Vec<String> = parse_tree(TREE).proc_macros.into_iter().collect();
        assert_eq!(got, vec!["rstest_macros", "serde_derive", "thiserror-impl"]);
    }

    #[test]
    fn empty_output_is_empty() {
        assert_eq!(parse_tree(""), TreeFacts::default());
    }
}
