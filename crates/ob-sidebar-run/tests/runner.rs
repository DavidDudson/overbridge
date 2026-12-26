//! The children a key starts: what the footer shows once each ends.

#[cfg(test)]
mod cases {
    use std::thread::yield_now;

    use ob_sidebar::Footer;
    use ob_sidebar_run::{ChildRunner, Ends, child_error};
    use pretty_assertions::assert_eq;

    fn sh(script: &str) -> ChildRunner {
        ChildRunner::new(vec![
            "sh".to_owned(),
            "-c".to_owned(),
            script.to_owned(),
            "overbridge".to_owned(),
        ])
    }

    fn settled(runner: &mut ChildRunner) -> Option<Footer> {
        // a real child ends within a moment; spin on its exit, with a bound
        for _try in 0..2_000_000 {
            if let Some(footer) = runner.finished() {
                return Some(footer);
            }

            yield_now();
        }

        None
    }

    #[test]
    fn errors_name_the_last_line_or_the_exit_code() {
        let table = [
            (
                "start a b",
                "x\noverbridge: no such repo\n\n",
                Some(1),
                "no such repo",
            ),
            ("start a b", "plain\n", Some(2), "plain"),
            (
                "start a b",
                "  \n",
                Some(3),
                "start a b failed with exit code 3",
            ),
            ("freeze w", "", None, "freeze w failed with exit code -1"),
        ];

        for (what, stderr, code, want) in table {
            assert_eq!(child_error(what, stderr, code), want, "{what} {stderr:?}");
        }
    }

    #[test]
    fn a_success_clears_a_busy_footer_and_a_failure_shows_why() {
        let mut ok = sh("exit 0");

        assert_eq!(ok.start("start", Ends::Footer, &[]), None);
        assert_eq!(settled(&mut ok), Some(Footer::Idle));

        let mut quiet = sh("exit 0");

        assert_eq!(quiet.start("review", Ends::Quietly, &[]), None);
        assert_eq!(settled(&mut quiet), None);
        assert_eq!(quiet.finished(), None);

        let mut bad = sh("echo 'overbridge: refused' >&2; exit 4");

        assert_eq!(bad.start("start", Ends::Footer, &[]), None);
        assert_eq!(
            settled(&mut bad),
            Some(Footer::Error {
                message: "refused".to_owned()
            })
        );
    }

    #[test]
    fn a_command_that_cannot_start_is_an_error_at_once() {
        let mut gone = ChildRunner::new(vec!["/nonexistent/overbridge".to_owned()]);
        let footer = gone.start("start", Ends::Footer, &[]);

        assert!(matches!(footer, Some(Footer::Error { .. })), "{footer:?}");
        assert_eq!(
            ChildRunner::new(Vec::new()).start("start", Ends::Footer, &[]),
            Some(Footer::Error {
                message: "Could not run start: no overbridge command".to_owned()
            })
        );
    }
}
