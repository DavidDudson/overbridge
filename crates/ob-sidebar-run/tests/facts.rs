//! The finish facts of a workspace against fake git reads and cache files.

#[cfg(test)]
mod cases {
    use std::collections::BTreeSet;
    use std::path::Path;

    use ob_sidebar::FinishFacts;
    use ob_sidebar_run::{Claim, GitFacts, Probe};
    use serde_json::json;

    fn held(meta: std::path::PathBuf) -> impl Fn(&str) -> Option<serde_json::Value> {
        move |ws| {
            let text = std::fs::read_to_string(meta.join(format!("top/{ws}.json"))).ok()?;

            serde_json::from_str(&text)
                .ok()
                .filter(|raw| ob_sidebar::top_cache_fault(raw).is_none())
        }
    }

    /// Fake git: a tree is dirty, unpushed or stashed when its path ends in the word; commits past is fixed.
    struct Fake {
        past: Option<u32>,
        contained: BTreeSet<String>,
    }

    fn ends(tree: &Path, word: &str) -> bool {
        tree.ends_with(word)
    }

    impl Probe for Fake {
        fn is_dirty(&self, tree: &Path) -> bool {
            ends(tree, "dirty")
        }
        fn has_stash(&self, tree: &Path, _branch: Option<&str>) -> bool {
            ends(tree, "stashed")
        }
        fn has_unpushed(&self, tree: &Path) -> bool {
            ends(tree, "unpushed")
        }
        fn contained_in_pr_head(&self, _tree: &Path, head: &str) -> bool {
            self.contained.contains(head)
        }
        fn commits_past(&self, _tree: &Path, _reference: &str) -> Option<u32> {
            self.past
        }
    }

    struct Rig {
        dir: tempfile::TempDir,
    }

    impl Rig {
        fn new(repos: &[&str]) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");

            for repo in repos {
                std::fs::create_dir_all(dir.path().join("root").join("ws").join(repo))
                    .expect("tree");
            }

            Self { dir }
        }

        fn write(&self, rel: &str, body: &serde_json::Value) {
            let file = self.dir.path().join("meta").join(rel);

            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, body.to_string()).expect("write");
        }

        fn facts(&self, probe: Fake, repos: &[&str]) -> Option<FinishFacts> {
            let claims: Vec<Claim> = repos
                .iter()
                .map(|repo| Claim {
                    repo: (*repo).to_owned(),
                    branch: Some("feat".to_owned()),
                })
                .collect();
            let reads = GitFacts::new(
                probe,
                self.dir.path().join("meta"),
                self.dir.path().join("root"),
                Box::new(move |ws| (ws == "ws").then(|| claims.clone())),
                Box::new(|_| Some("main".to_owned())),
            )
            .holding(Box::new(held(self.dir.path().join("meta"))));

            reads.facts(if repos.is_empty() { "gone" } else { "ws" })
        }
    }

    fn fake(past: Option<u32>) -> Fake {
        Fake {
            past,
            contained: BTreeSet::from(["abc".to_owned()]),
        }
    }

    fn summary(found: Option<FinishFacts>) -> (bool, bool, bool, u32) {
        let facts = found.expect("facts");

        (facts.clean, facts.landed, facts.ahead, facts.open_proposals)
    }

    #[test]
    fn a_workspace_with_no_cache_is_judged_on_git_alone() {
        let rig = Rig::new(&["tidy"]);

        assert_eq!(
            summary(rig.facts(fake(Some(2)), &["tidy"])),
            (true, false, true, 0)
        );
        assert_eq!(
            summary(rig.facts(fake(Some(0)), &["tidy"])),
            (true, false, false, 0)
        );
        assert_eq!(
            summary(rig.facts(fake(None), &["tidy"])),
            (true, false, true, 0)
        );
    }

    #[test]
    fn dirty_unpushed_or_stashed_work_is_not_clean() {
        let rig = Rig::new(&["dirty", "unpushed", "stashed"]);

        assert!(!summary(rig.facts(fake(Some(0)), &["dirty"])).0);
        assert!(!summary(rig.facts(fake(Some(0)), &["unpushed"])).0);
        assert!(!summary(rig.facts(fake(Some(0)), &["stashed"])).0);
    }

    #[test]
    fn an_open_pr_lands_the_branch_and_ends_the_ahead_check() {
        let rig = Rig::new(&["tidy"]);

        rig.write(
            "top/ws.json",
            &json!({ "prsOpen": true, "branches": { "tidy": "feat" }, "links": [], "at": 1 }),
        );

        assert_eq!(
            summary(rig.facts(fake(Some(5)), &["tidy"])),
            (true, true, false, 0)
        );
    }

    #[test]
    fn a_merged_pr_is_clean_only_when_head_is_in_the_pr_head() {
        let rig = Rig::new(&["tidy", "unpushed"]);

        rig.write("top/ws.json", &json!({ "merged": { "tidy": "abc", "unpushed": "zzz" }, "branches": { "tidy": "feat", "unpushed": "feat" }, "links": [], "at": 1 }));

        assert_eq!(
            summary(rig.facts(fake(Some(0)), &["tidy"])),
            (true, true, false, 0)
        );
        assert_eq!(
            summary(rig.facts(fake(Some(0)), &["unpushed"])),
            (false, true, false, 0)
        );
    }

    #[test]
    fn a_cache_for_another_branch_or_with_a_wrong_shape_is_ignored() {
        let rig = Rig::new(&["tidy"]);

        rig.write(
            "top/ws.json",
            &json!({ "prsOpen": true, "branches": { "tidy": "old" }, "links": [], "at": 1 }),
        );
        assert_eq!(
            summary(rig.facts(fake(Some(1)), &["tidy"])),
            (true, false, true, 0)
        );
        rig.write(
            "top/ws.json",
            &json!({ "prsOpen": "yes", "links": [], "at": 1 }),
        );
        assert_eq!(
            summary(rig.facts(fake(Some(1)), &["tidy"])),
            (true, false, true, 0)
        );
    }

    #[test]
    fn only_pending_and_changed_proposals_are_open() {
        let rig = Rig::new(&["tidy"]);

        rig.write("propose/ws.json", &json!({ "v": 1, "proposals": [{ "status": "pending" }, { "status": "changed" }, { "status": "approved" }] }));
        assert_eq!(summary(rig.facts(fake(Some(0)), &["tidy"])).3, 2);
        rig.write(
            "propose/ws.json",
            &json!({ "v": 2, "proposals": [{ "status": "pending" }] }),
        );
        assert_eq!(summary(rig.facts(fake(Some(0)), &["tidy"])).3, 0);
    }

    #[test]
    fn a_workspace_the_state_lacks_has_no_facts() {
        assert!(Rig::new(&[]).facts(fake(Some(0)), &[]).is_none());
    }
}
