//! The scenarios and their names.

/// One canned state of the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// The frozen fixtures: two workspaces, a PR, a request, a proposal.
    Full,
    /// Every list empty.
    Empty,
    /// Eighty workspaces and long PR and work lists.
    Many,
    /// Titles, goals and messages far longer than a row.
    Long,
    /// Non-Latin text, emoji and right-to-left runs in every title.
    Unicode,
    /// Every agent waiting for input, with requests open.
    Waiting,
    /// Failing, conflicting and merged PRs.
    CiFailing,
    /// Every view reads; an action fails, as a refused backup push does.
    ActionFails,
    /// Every view answers 500.
    Errors,
    /// Every view answers the bare router 404 of an older obd.
    OldServer,
    /// The connection is accepted and dropped without a reply.
    Offline,
    /// One workspace in each sidebar group, with everything a card shows.
    Groups,
    /// A permission prompt, a command to run by hand, a tainted request and an expired one.
    Requests,
    /// No workspace, and a work list to start one from.
    Vacant,
    /// The server still attaching to the running agents.
    Restoring,
    /// One workspace per pane header case: no PR, draft, failing, stacked and multi-repo.
    Headers,
}

impl Scenario {
    /// Every scenario, in the order the palette lists them.
    pub const ALL: [Self; 16] = [
        Self::Full,
        Self::Empty,
        Self::Many,
        Self::Long,
        Self::Unicode,
        Self::Waiting,
        Self::CiFailing,
        Self::ActionFails,
        Self::Errors,
        Self::OldServer,
        Self::Offline,
        Self::Groups,
        Self::Requests,
        Self::Vacant,
        Self::Restoring,
        Self::Headers,
    ];

    /// The name `OB_GUI_STUB` and the palette use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Empty => "empty",
            Self::Many => "many",
            Self::Long => "long",
            Self::Unicode => "unicode",
            Self::Waiting => "waiting",
            Self::CiFailing => "ci-failing",
            Self::ActionFails => "action-fails",
            Self::Errors => "errors",
            Self::OldServer => "old-server",
            Self::Offline => "offline",
            Self::Groups => "groups",
            Self::Requests => "requests",
            Self::Vacant => "vacant",
            Self::Restoring => "restoring",
            Self::Headers => "headers",
        }
    }

    /// The scenario called `text`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.name() == text)
    }

    /// The names of all scenarios, for a message that says what is allowed.
    #[must_use]
    pub fn names() -> String {
        Self::ALL.map(Self::name).join(", ")
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_name_parses_back_to_its_scenario() {
        for scenario in Scenario::ALL {
            assert_eq!(Scenario::parse(scenario.name()), Some(scenario));
        }
        assert_eq!(Scenario::parse("nope"), None);
        assert_eq!(
            Scenario::names(),
            "full, empty, many, long, unicode, waiting, ci-failing, action-fails, errors, old-server, offline, groups, requests, vacant, restoring, headers"
        );
    }
}
