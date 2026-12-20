//! The stack layers, default branch and head time reads.

#[cfg(test)]
mod cases {
    use std::fs;
    use std::path::Path;

    use ob_sidebar_run::{base_branch, head_time, registered_branch, stack_layers};
    use pretty_assertions::assert_eq;

    const CATALOG: &str = r#"{"stacks":[{"number":7,"trunk":{"branch":"main"},"branches":[{"branch":"a"},{"branch":"b"}]},{"trunk":{"branch":"main"},"branches":[{"branch":"solo"}]}]}"#;

    fn root_with(catalog: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap_or_else(|fault| panic!("{fault}"));
        let bare = root.path().join(".bare").join("app.git");

        fs::create_dir_all(&bare).unwrap_or_else(|fault| panic!("{fault}"));

        if let Some(text) = catalog {
            fs::write(bare.join("gh-stack"), text).unwrap_or_else(|fault| panic!("{fault}"));
        }

        root
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_branch_lists_the_layers_of_its_stack() {
        let root = root_with(Some(CATALOG));
        let cases = [
            ("a", names(&["a", "b"])),
            ("b", names(&["a", "b"])),
            ("solo", Vec::new()),
            ("other", Vec::new()),
            ("", Vec::new()),
        ];

        for (branch, expected) in cases {
            assert_eq!(
                stack_layers(root.path(), "app", branch),
                expected,
                "{branch}"
            );
        }
    }

    #[test]
    fn an_unreadable_or_missing_catalog_lists_no_layers() {
        let bad = [Some("not json"), Some(r#"{"stacks": 3}"#), None];

        for catalog in bad {
            let root = root_with(catalog);

            assert_eq!(stack_layers(root.path(), "app", "a"), Vec::<String>::new());
        }
    }

    #[test]
    fn the_registered_branch_wins_over_the_probe() {
        let toml =
            "[repos.app]\nurl = \"u\"\ndefault_branch = \"trunk\"\n\n[repos.web]\nurl = \"v\"\n";
        let cases = [("app", Some("trunk")), ("web", None), ("none", None)];

        for (repo, expected) in cases {
            assert_eq!(registered_branch(toml, repo).as_deref(), expected, "{repo}");
        }

        assert_eq!(registered_branch("[[[", "app"), None);
        assert_eq!(
            registered_branch("[repos.app]\ndefault_branch = \"\"\n", "app"),
            None
        );
    }

    #[test]
    fn the_probe_fills_in_an_unregistered_branch() {
        let cases = [
            (Some("trunk"), Some("main"), Some("trunk")),
            (None, Some("main"), Some("main")),
            (None, None, None),
            (None, Some(""), None),
        ];

        for (registered, probed, expected) in cases {
            let found = base_branch(registered.map(str::to_owned), || probed.map(str::to_owned));

            assert_eq!(found.as_deref(), expected);
        }
    }

    #[test]
    fn the_head_time_is_the_commit_time_in_ms() {
        let tree = Path::new("/w/app");

        assert_eq!(head_time(|_| Some(1_700_000_000_000), tree), Some(1.7e12));
        assert_eq!(head_time(|_| None, tree), None);
        assert_eq!(
            head_time(|seen| (seen == tree).then_some(5), tree),
            Some(5.0)
        );
    }
}
