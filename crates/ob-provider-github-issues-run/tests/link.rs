//! Which pairs this tracker links, and with what words.

use std::cell::RefCell;

use ob_refresh::worklist_board::{Out, Runner};
use ob_refresh::worklist_link::{End, LinkError, link};
use pretty_assertions::assert_eq;
use rstest::rstest;

#[derive(Default)]
struct Tracker {
    ran: RefCell<Vec<String>>,
    down: bool,
}

impl Runner for Tracker {
    fn run(&self, cmd: &[String]) -> Out {
        self.ran.borrow_mut().push(cmd.join(" "));

        Out {
            ok: !self.down,
            stdout: "77\n".to_owned(),
            stderr: "no\n".to_owned(),
        }
    }
}

const ONE: &str = "https://github.com/acme/app/issues/1";

const fn end<'a>(key: &'a str, url: &'a str) -> End<'a> {
    End {
        key,
        url: Some(url),
    }
}

const TWO: &str = "https://github.com/acme/lib/issues/2";

#[test]
fn two_issues_are_linked() {
    let tracker = Tracker::default();

    link(
        &[ob_provider_github_issues_run::LINK],
        &tracker,
        end("app#1", ONE),
        end("lib#2", TWO),
    )
    .expect("linked");

    assert_eq!(
        *tracker.ran.borrow(),
        [
            "gh api --hostname github.com repos/acme/lib/issues/2 --jq .id",
            "gh api --hostname github.com --method POST repos/acme/app/issues/1/dependencies/blocked_by -F issue_id=77",
        ]
    );
}

#[rstest]
#[case::a_ticket(end("ENG-1", "j/1"), end("app#1", ONE))]
#[case::pull_request(end("app#1", ONE), end("app#3", "https://github.com/acme/app/pull/3"))]
#[case::no_pages(End { key: "app#1", url: None }, End { key: "app#2", url: None })]
fn a_pair_that_is_not_two_issues_is_not_written(
    #[case] blocked: End<'_>,
    #[case] blocker: End<'_>,
) {
    let tracker = Tracker::default();

    let refused = link(
        &[ob_provider_github_issues_run::LINK],
        &tracker,
        blocked,
        blocker,
    );

    assert!(matches!(refused, Err(LinkError::Unlinkable)));
    assert!(tracker.ran.borrow().is_empty());
}

#[test]
fn a_refused_write_says_what_the_tracker_said() {
    let tracker = Tracker {
        down: true,
        ..Tracker::default()
    };

    let refused = link(
        &[ob_provider_github_issues_run::LINK],
        &tracker,
        end("app#1", ONE),
        end("lib#2", TWO),
    );

    assert!(matches!(refused, Err(LinkError::Tracker(why)) if why == "no"));
}
