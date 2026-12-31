//! Writes a confirmed blocker to the tracker that holds both items, as that tracker's own dependency: a Jira "Blocks"
//! link or a GitHub "blocked by" issue dependency.

use crate::worklist_board::Runner;
use ob_ids::is_jira_key;
use url::{Position, Url};

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("only two Jira tickets or two GitHub issues can be linked")]
    Unlinkable,
    #[error("the tracker refused the link: {0}")]
    Tracker(String),
}

/// One side of a dependency: the work list's key and, for a GitHub item, its page.
#[derive(Debug, Clone, Copy)]
pub struct End<'a> {
    pub key: &'a str,
    pub url: Option<&'a str>,
}

struct Issue {
    host: String,
    path: String,
}

/// The API path of the issue page `url`; a pull request has no dependencies.
fn issue_of(url: &str) -> Option<Issue> {
    let page = Url::parse(url).ok().filter(|page| {
        page.scheme() == "https" && page.query().is_none() && page.fragment().is_none()
    })?;
    let parts: Vec<&str> = page.path_segments()?.collect();
    let &[owner, repo, "issues", number] = parts.as_slice() else {
        return None;
    };

    number.parse::<u64>().ok().map(|number| Issue {
        host: page[Position::BeforeUsername..Position::AfterPort].to_owned(),
        path: format!("repos/{owner}/{repo}/issues/{number}"),
    })
}

fn call(runner: &dyn Runner, words: &[&str]) -> Result<String, LinkError> {
    let cmd: Vec<String> = words.iter().map(|&word| word.to_owned()).collect();
    let out = runner.run(&cmd);

    if out.ok {
        Ok(out.stdout)
    } else {
        Err(LinkError::Tracker(out.stderr.trim().to_owned()))
    }
}

/// Record that `waits` is blocked by `on`.
///
/// # Errors
/// No tracker can hold the pair, or the tracker refuses the write.
pub fn link(runner: &dyn Runner, waits: End<'_>, on: End<'_>) -> Result<(), LinkError> {
    if is_jira_key(waits.key) && is_jira_key(on.key) {
        // jira-cli takes the inward issue first, which is the one that blocks
        return call(
            runner,
            &["jira", "issue", "link", on.key, waits.key, "Blocks"],
        )
        .map(drop);
    }

    let (Some(waiting), Some(holding)) = (waits.url.and_then(issue_of), on.url.and_then(issue_of))
    else {
        return Err(LinkError::Unlinkable);
    };

    // the dependency names the blocker by its database id, not its number
    let id = call(
        runner,
        &[
            "gh",
            "api",
            "--hostname",
            &holding.host,
            &holding.path,
            "--jq",
            ".id",
        ],
    )?;

    call(
        runner,
        &[
            "gh",
            "api",
            "--hostname",
            &waiting.host,
            "--method",
            "POST",
            &format!("{}/dependencies/blocked_by", waiting.path),
            "-F",
            &format!("issue_id={}", id.trim()),
        ],
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::worklist_board::Out;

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
    const TWO: &str = "https://github.com/acme/lib/issues/2";

    fn end<'a>(key: &'a str, url: &'a str) -> End<'a> {
        End {
            key,
            url: Some(url),
        }
    }

    #[rstest]
    #[case::jira(
        end("ENG-1", "j/1"),
        end("OPS-2", "j/2"),
        &["jira issue link OPS-2 ENG-1 Blocks"]
    )]
    #[case::github(
        end("app#1", ONE),
        end("lib#2", TWO),
        &[
            "gh api --hostname github.com repos/acme/lib/issues/2 --jq .id",
            "gh api --hostname github.com --method POST repos/acme/app/issues/1/dependencies/blocked_by -F issue_id=77",
        ]
    )]
    fn a_link_is_written_to_the_tracker(
        #[case] blocked: End<'_>,
        #[case] blocker: End<'_>,
        #[case] ran: &[&str],
    ) {
        let tracker = Tracker::default();

        link(&tracker, blocked, blocker).expect("linked");

        assert_eq!(*tracker.ran.borrow(), ran);
    }

    #[rstest]
    #[case::across_trackers(end("ENG-1", "j/1"), end("app#1", ONE))]
    #[case::pull_request(end("app#1", ONE), end("app#3", "https://github.com/acme/app/pull/3"))]
    #[case::no_pages(End { key: "app#1", url: None }, End { key: "app#2", url: None })]
    fn a_pair_no_tracker_holds_is_not_written(#[case] blocked: End<'_>, #[case] blocker: End<'_>) {
        let tracker = Tracker::default();

        let refused = link(&tracker, blocked, blocker);

        assert!(matches!(refused, Err(LinkError::Unlinkable)));
        assert!(tracker.ran.borrow().is_empty());
    }

    #[test]
    fn a_refused_write_says_what_the_tracker_said() {
        let tracker = Tracker {
            down: true,
            ..Tracker::default()
        };

        let refused = link(&tracker, end("app#1", ONE), end("lib#2", TWO));

        assert!(matches!(refused, Err(LinkError::Tracker(why)) if why == "no"));
    }
}
