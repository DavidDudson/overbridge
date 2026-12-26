//! The action keys: the artifacts overlay, the proposals review, freeze and kill.

mod common;

#[cfg(test)]
mod cases {
    use ob_mux::tmux::{Direction, MuxPane};
    use ob_sidebar::{ActionHost as _, Footer};
    use ob_sidebar_run::{MuxActions, Site};
    use pretty_assertions::assert_eq;

    use super::common::Fake;

    fn actions<'a>(
        mux: &'a Fake,
        meta: &'a std::path::Path,
        own: &'a str,
        program: &'a [String],
    ) -> MuxActions<'a> {
        MuxActions::new(Site {
            mux,
            meta,
            own,
            cwd: "/work/a",
            program,
            remove: &|_ws| Some("unsaved work".to_owned()),
        })
    }

    fn sh(script: &str) -> Vec<String> {
        vec![
            "sh".to_owned(),
            "-c".to_owned(),
            script.to_owned(),
            "overbridge".to_owned(),
        ]
    }

    #[test]
    fn the_artifacts_overlay_opens_beside_the_own_pane_or_the_claude_one() {
        let program = vec!["ob".to_owned()];
        let dir = tempfile::tempdir().expect("tempdir");
        let mut mux = Fake::new();

        mux.own = Some("%1".to_owned());
        assert_eq!(
            actions(&mux, dir.path(), "a", &program).open_artifacts(),
            None
        );

        let mut found = Fake::new();

        found.panes = vec![MuxPane {
            id: "%7".to_owned(),
            title: "a · claude".to_owned(),
            tab: "a".to_owned(),
            exited: false,
        }];
        assert_eq!(
            actions(&found, dir.path(), "a", &program).open_artifacts(),
            None
        );

        let mut orchestration = Fake::new();

        orchestration.opens = false;
        assert_eq!(
            actions(&orchestration, dir.path(), "@prs", &program).open_artifacts(),
            Some("Could not open the artifacts viewer".to_owned())
        );

        let first = mux.opened.borrow()[0].clone();

        assert_eq!(
            (
                first.anchor,
                first.title,
                first.cwd,
                first.command,
                first.floating,
                first.direction
            ),
            (
                "%1".to_owned(),
                "a · artifacts".to_owned(),
                "/work/a".to_owned(),
                vec![
                    "ob".to_owned(),
                    "artifacts".to_owned(),
                    "viewer".to_owned(),
                    "--ws".to_owned(),
                    "a".to_owned()
                ],
                true,
                Direction::Right
            )
        );
        assert_eq!(found.opened.borrow()[0].anchor, "%7");
        assert_eq!(
            orchestration.opened.borrow()[0].command,
            vec![
                "ob".to_owned(),
                "artifacts".to_owned(),
                "viewer".to_owned(),
                "--all".to_owned()
            ]
        );
    }

    #[test]
    fn a_review_needs_a_pending_proposal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mux = Fake::new();
        let program = sh("exit 0");
        let mut action = actions(&mux, dir.path(), "a", &program);

        assert!(!action.proposals_waiting());
        assert_eq!(
            action.review(),
            Some("a has no proposals waiting".to_owned())
        );

        std::fs::create_dir_all(dir.path().join("propose")).expect("folder");
        std::fs::write(dir.path().join("propose/a.json"), r#"{"v":1,"proposals":[{"id":1,"dir":"d","file":"f","kind":"docs","why":"w","diff":"x","status":"pending","rev":1}]}"#).expect("batch");

        assert!(action.proposals_waiting());
        assert_eq!(action.review(), None);
    }

    #[test]
    fn freeze_clears_the_footer_on_success_and_shows_why_on_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mux = Fake::new();
        let good = sh("exit 0");
        let bad = sh("echo 'overbridge: has unsaved work' >&2; exit 1");
        let mut ok = actions(&mux, dir.path(), "a", &good);
        let mut fail = actions(&mux, dir.path(), "a", &bad);

        ok.freeze();
        fail.freeze();

        let done = |action: &mut MuxActions<'_>| (0..2_000_000).find_map(|_| action.finished());

        assert_eq!(done(&mut ok), Some(Footer::Idle));
        assert_eq!(
            done(&mut fail),
            Some(Footer::Error {
                message: "has unsaved work".to_owned()
            })
        );
    }

    #[test]
    fn a_kill_is_what_removal_answers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mux = Fake::new();
        let program = Vec::new();

        assert_eq!(
            actions(&mux, dir.path(), "a", &program).kill(),
            Some("unsaved work".to_owned())
        );
    }
}
