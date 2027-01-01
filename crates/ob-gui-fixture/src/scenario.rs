#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// The frozen fixtures: two workspaces, a PR, a request, a proposal.
    Full,
    /// `full`, with `guard.browser-mcp` on, so the window shares its browser.
    SharedBrowser,
    Empty,
    /// Eighty workspaces and long PR and work lists.
    Many,
    /// Titles, goals and messages far longer than a row.
    Long,
    /// Non-Latin text, emoji and right-to-left runs in every title.
    Unicode,
    /// Every agent waiting for input, with requests open.
    Waiting,
    /// Every agent stopped on an expired Claude login.
    LoginExpired,
    /// Failing, conflicting and merged PRs.
    CiFailing,
    /// Views read; an action fails, like a refused backup push.
    ActionFails,
    /// Every view answers 500.
    Errors,
    /// The bare router 404 of an older obd.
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
    Orchestrator,
    /// The Finished screen, open.
    Finished,
    /// An armada with items merged, running and waiting.
    ArmadaRunning,
    /// An armada with a stalled item and a frozen workspace waiting on it.
    ArmadaBlocked,
    /// An armada whose every item landed.
    ArmadaFinished,
    /// A loop with a ticket running, one waiting on you, one queued and one blocked.
    LoopRunning,
    /// The Audit screen, open.
    Audit,
    /// The Changelog screen, open.
    Changelog,
    /// Perf's Checks view, open.
    Checks,
    /// The Perf screen, open.
    Perf,
    /// The Work screen, open.
    Work,
    /// The Running screen, open.
    Running,
    /// `full`, with steps: start a work item, decide a request, advance `pr-opened`.
    Demo,
    Prs,
    /// `full`, with the review workspace that holds findings.
    HeldReview,
    /// An agent the watch stopped nudging, with a check result that never reached it.
    Stuck,
    /// `groups`, with the screensaver over it.
    Screensaver,
    /// `many`, with each diff's file text, for `just gui-bench`.
    Bench,
    /// Five armadas at one planet, for the screensaver.
    ArmadaFleet,
    /// `full`, with two key changes marked on the diff.
    KeyChanges,
    /// `full`, with a changed function among unchanged ones in each diff.
    Signatures,
    /// `full`, with the first workspace's plan waiting for approval.
    PlanApproval,
    /// `full`, with agent verdicts on the changes of each diff.
    Matters,
    /// A command handed to you that waits, and one that runs and waits for a sign-in.
    Handed,
    /// `full`, with the first workspace's agent in the SDK view, mid-turn.
    SdkView,
}

impl Scenario {
    /// In palette order.
    pub const ALL: [Self; 43] = [
        Self::Full,
        Self::SharedBrowser,
        Self::Empty,
        Self::Many,
        Self::Long,
        Self::Unicode,
        Self::Waiting,
        Self::LoginExpired,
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
        Self::Orchestrator,
        Self::Finished,
        Self::ArmadaRunning,
        Self::ArmadaBlocked,
        Self::ArmadaFinished,
        Self::LoopRunning,
        Self::Audit,
        Self::Changelog,
        Self::Checks,
        Self::Perf,
        Self::Work,
        Self::Running,
        Self::Demo,
        Self::Bench,
        Self::Prs,
        Self::Stuck,
        Self::ArmadaFleet,
        Self::KeyChanges,
        Self::Signatures,
        Self::PlanApproval,
        Self::Matters,
        Self::Screensaver,
        Self::HeldReview,
        Self::Handed,
        Self::SdkView,
    ];

    /// Used by `OB_GUI_STUB` and the palette.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::SharedBrowser => "shared-browser",
            Self::Empty => "empty",
            Self::Many => "many",
            Self::Long => "long",
            Self::Unicode => "unicode",
            Self::Waiting => "waiting",
            Self::LoginExpired => "login-expired",
            Self::CiFailing => "ci-failing",
            Self::ActionFails => "action-fails",
            Self::Errors => "errors",
            Self::OldServer => "old-server",
            Self::Offline => "offline",
            Self::Groups => "groups",
            Self::Requests => "requests",
            Self::Handed => "handed",
            Self::SdkView => "sdk-view",
            Self::Vacant => "vacant",
            Self::Restoring => "restoring",
            Self::Headers => "headers",
            Self::Orchestrator => "orchestrator",
            Self::Finished => "finished",
            Self::ArmadaRunning => "armada-running",
            Self::ArmadaBlocked => "armada-blocked",
            Self::ArmadaFinished => "armada-finished",
            Self::LoopRunning => "loop-running",
            Self::Audit => "audit",
            Self::Changelog => "changelog",
            Self::Checks => "checks",
            Self::Perf => "perf",
            Self::Work => "work",
            Self::Running => "running",
            Self::Demo => "demo",
            Self::Bench => "bench",
            Self::Prs => "prs",
            Self::Stuck => "stuck",
            Self::ArmadaFleet => "armada-fleet",
            Self::KeyChanges => "key-changes",
            Self::Signatures => "signatures",
            Self::PlanApproval => "plan-approval",
            Self::Matters => "matters",
            Self::Screensaver => "screensaver",
            Self::HeldReview => "held-review",
        }
    }

    /// The workspace a window starts in the SDK view.
    #[must_use]
    pub fn sdk_view(self) -> Option<&'static str> {
        (self == Self::SdkView).then_some(crate::chat::WS)
    }

    #[must_use]
    pub fn opens(self) -> Option<&'static str> {
        [
            (Self::Orchestrator, "@root"),
            (Self::Finished, "@finished"),
            (Self::Audit, "@audit"),
            (Self::ArmadaRunning, "@armada"),
            (Self::ArmadaBlocked, "@armada"),
            (Self::ArmadaFinished, "@armada"),
            (Self::Changelog, "@changelog"),
            (Self::Checks, "@checks"),
            (Self::Perf, "@perf"),
            (Self::Work, "@work"),
            (Self::Running, "@running"),
        ]
        .into_iter()
        .find_map(|(scenario, tab)| (scenario == self).then_some(tab))
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.name() == text)
    }

    /// For a message listing what is allowed.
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
            "full, shared-browser, empty, many, long, unicode, waiting, login-expired, ci-failing, action-fails, errors, old-server, offline, groups, requests, vacant, restoring, headers, orchestrator, finished, armada-running, armada-blocked, armada-finished, loop-running, audit, changelog, checks, perf, work, running, demo, bench, prs, stuck, armada-fleet, key-changes, signatures, plan-approval, matters, screensaver, held-review, handed, sdk-view"
        );
    }
}
