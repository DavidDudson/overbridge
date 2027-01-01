//! Which pairs this tracker links, and with what words.

use std::cell::RefCell;

use ob_refresh::worklist_board::{Out, Runner};
use ob_refresh::worklist_link::{End, LinkError, link};
use pretty_assertions::assert_eq;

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

#[test]
fn two_tickets_are_linked() {
    let tracker = Tracker::default();

    link(
        &[ob_provider_jira_run::LINK],
        &tracker,
        end("ENG-1", "j/1"),
        end("OPS-2", "j/2"),
    )
    .expect("linked");

    assert_eq!(
        *tracker.ran.borrow(),
        ["jira issue link OPS-2 ENG-1 Blocks"]
    );
}

#[test]
fn a_ticket_and_an_issue_are_not_linked() {
    let tracker = Tracker::default();

    let refused = link(
        &[ob_provider_jira_run::LINK],
        &tracker,
        end("ENG-1", "j/1"),
        end("app#1", ONE),
    );

    assert!(matches!(refused, Err(LinkError::Unlinkable)));
    assert!(tracker.ran.borrow().is_empty());
}
