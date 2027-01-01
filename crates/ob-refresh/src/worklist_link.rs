//! Writes a confirmed blocker to the tracker that holds both items, as that tracker's own dependency. Each tracker's
//! provider crate writes its own.

use crate::worklist_board::Runner;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("only two Jira tickets or two GitHub issues can be linked")]
    Unlinkable,
    #[error("the tracker refused the link: {0}")]
    Tracker(String),
}

/// One side of a dependency: the work list's key and, where it has one, its page.
#[derive(Debug, Clone, Copy)]
pub struct End<'a> {
    pub key: &'a str,
    pub url: Option<&'a str>,
}

/// Records that the first item is blocked by the second, none when the tracker does not hold the pair.
pub type Link = fn(&dyn Runner, End<'_>, End<'_>) -> Option<Result<(), LinkError>>;

/// One tracker's dependency writes.
#[derive(Debug, Clone, Copy)]
pub struct LinkProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// Its items are tickets on a server of their own, not the forge's issues: it is asked first, as a ticket's
    /// page may be a forge issue.
    pub tickets: bool,
    pub link: Link,
}

/// The linked trackers' dependency writes.
pub type LinkProviders = &'static [LinkProvider];

/// Run a tracker's program, answering what it printed.
///
/// # Errors
/// The program failed; the error holds what it said.
pub fn call(runner: &dyn Runner, words: &[&str]) -> Result<String, LinkError> {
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
pub fn link(
    providers: LinkProviders,
    runner: &dyn Runner,
    waits: End<'_>,
    on: End<'_>,
) -> Result<(), LinkError> {
    let tickets = providers.iter().filter(|provider| provider.tickets);
    let rest = providers.iter().filter(|provider| !provider.tickets);

    tickets
        .chain(rest)
        .find_map(|provider| (provider.link)(runner, waits, on))
        .unwrap_or(Err(LinkError::Unlinkable))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::worklist_board::Out;

    struct Silent;

    impl Runner for Silent {
        fn run(&self, _: &[String]) -> Out {
            Out {
                ok: false,
                stdout: String::new(),
                stderr: String::new(),
            }
        }
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the port answers none for a tracker that takes the link"
    )]
    fn refuses(_: &dyn Runner, waits: End<'_>, _: End<'_>) -> Option<Result<(), LinkError>> {
        Some(Err(LinkError::Tracker(waits.key.to_owned())))
    }

    const fn passes(_: &dyn Runner, _: End<'_>, _: End<'_>) -> Option<Result<(), LinkError>> {
        None
    }

    const ISSUES: LinkProvider = LinkProvider {
        name: "issues",
        tickets: false,
        link: refuses,
    };
    const TICKETS: LinkProvider = LinkProvider {
        name: "tickets",
        tickets: true,
        link: |_, _, _| Some(Ok(())),
    };
    const OTHER: LinkProvider = LinkProvider {
        name: "other",
        tickets: true,
        link: passes,
    };

    #[rstest]
    #[case::tickets_are_asked_first(&[ISSUES, TICKETS], "ok")]
    #[case::one_that_does_not_hold_the_pair_is_passed(&[OTHER, ISSUES], "the tracker refused the link: a")]
    #[case::nobody_holds_it(&[OTHER], "only two Jira tickets or two GitHub issues can be linked")]
    fn the_tracker_holding_the_pair_writes_it(
        #[case] providers: &[LinkProvider],
        #[case] want: &str,
    ) {
        let providers: LinkProviders = Vec::leak(providers.to_vec());
        let end = End {
            key: "a",
            url: None,
        };

        let said = link(providers, &Silent, end, end)
            .map_or_else(|why| why.to_string(), |()| "ok".to_owned());

        assert_eq!(said, want);
    }
}
