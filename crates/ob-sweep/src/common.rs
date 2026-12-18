//! What every removal path shares: the orchestration-tab skip, the removing check and the port error.

use ob_gh::parse_utc;
use ob_proto::state::WorkspaceState;
use thiserror::Error;

/// How long a removal mark hides the workspace before its worker has written its pid.
pub const REMOVING_GRACE_MS: u64 = 30_000;

/// The tabs for work across workspaces (`ORCHESTRATION_TABS` in `src/orchestration.ts`).
const ORCHESTRATION_TABS: [&str; 7] = [
    "@root",
    "@work",
    "@prs",
    "@requests",
    "@local-review",
    "@perf",
    "@explore",
];

/// Whether `name` is an orchestration tab, which no removal path may touch.
#[must_use]
pub fn is_orchestration_tab(name: &str) -> bool {
    ORCHESTRATION_TABS.contains(&name)
}

/// Whether `w` is being removed in the background right now. A mark whose worker died (no live pid once the grace period is
/// over) no longer counts, so a killed worker never hides a workspace for good.
pub fn is_removing(workspace: &WorkspaceState, now: u64, alive: impl FnOnce(u64) -> bool) -> bool {
    let Some(removing) = &workspace.removing else {
        return false;
    };
    if let Some(pid) = removing.pid {
        return alive(pid);
    }
    parse_utc(&removing.since)
        .is_some_and(|since| i128::from(now) - i128::from(since) < i128::from(REMOVING_GRACE_MS))
}

/// Whether a value read at `at` is stale at `now` for `max_age_ms`: older than that, or stamped further ahead than that.
#[must_use]
pub const fn is_older(at: u64, now: u64, max_age_ms: u64) -> bool {
    now.saturating_sub(at) > max_age_ms || at.saturating_sub(now) > max_age_ms
}

/// A port check failed (git, GitHub or state could not be read); the rule keeps the workspace and reports why.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct PortError(String);

impl PortError {
    /// A failure with the message the user sees.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_proto::state::Removing;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn removing(pid: Option<u64>, since: &str) -> WorkspaceState {
        let mut workspace = crate::sweep::tests_support::workspace(BTreeMap::new());
        workspace.removing = Some(Removing {
            since: since.into(),
            cause: None,
            pid,
            extra: ob_proto::Extra::new(),
        });
        workspace
    }

    #[rstest]
    #[case::orchestrator("@root", true)]
    #[case::explore("@explore", true)]
    #[case::retired("@checks", false)]
    #[case::workspace("ws1", false)]
    fn orchestration(#[case] name: &str, #[case] want: bool) {
        assert_eq!(is_orchestration_tab(name), want);
    }

    #[rstest]
    #[case::live_pid(Some(4), "2026-01-01T00:00:00Z", true, true)]
    #[case::dead_pid_inside_grace(Some(4), "2026-01-01T00:00:00Z", false, false)]
    #[case::no_pid_inside_grace(None, "2026-01-01T00:00:00Z", false, true)]
    #[case::no_pid_past_grace(None, "2025-12-31T23:00:00Z", false, false)]
    #[case::unreadable_time(None, "soon", true, false)]
    fn removal_mark(
        #[case] pid: Option<u64>,
        #[case] since: &str,
        #[case] alive: bool,
        #[case] want: bool,
    ) {
        let now = 1_767_225_600_000 + 10_000;
        assert_eq!(is_removing(&removing(pid, since), now, |_| alive), want);
    }

    #[test]
    fn no_mark_is_not_removing() {
        let workspace = crate::sweep::tests_support::workspace(BTreeMap::new());
        assert!(!is_removing(&workspace, 0, |_| true));
    }

    #[rstest]
    #[case::fresh(1_000, 1_500, false)]
    #[case::edge(1_000, 2_000, false)]
    #[case::old(1_000, 2_001, true)]
    #[case::ahead_edge(2_000, 1_000, false)]
    #[case::ahead(2_001, 1_000, true)]
    fn older(#[case] at: u64, #[case] now: u64, #[case] want: bool) {
        assert_eq!(is_older(at, now, 1_000), want);
    }
}
