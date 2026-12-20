//! What the merged-PR sweep does with a workspace blocked on another workspace (`blockVerdict` of `src/block.ts`).

use ob_gh::parse_utc;
use ob_proto::state::{CleanupCause, CleanupOutcome, CleanupRecord, WorkspaceBlocker};

/// What the sweep does with one blocked workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockerVerdict {
    /// The blocker is still open: keep waiting.
    Wait,
    /// The blocker's PRs merged: thaw the workspace.
    Merged,
    /// The blocker is gone and nothing says it merged: surface it, thaw nothing.
    Gone,
}

/// What the sweep knows of the blocker.
#[derive(Debug, Clone, Copy)]
pub struct BlockerFacts<'facts> {
    /// The blocker workspace is still in state.
    pub present: bool,
    /// Its claimed PRs have all merged (its top cache).
    pub merged: bool,
    /// Finished removals, newest last.
    pub cleanups: &'facts [CleanupRecord],
    /// When the block was set (ISO): removals before it belong to an older workspace of that name.
    pub since: &'facts str,
}

/// One decision: the verdict and the reason to log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockerDecision {
    pub verdict: BlockerVerdict,
    pub why: String,
}

/// Decide one blocked workspace. A blocker removed by the merged-PR sweep merged; any other removal is not a merge.
#[must_use]
pub fn blocker_verdict(name: &str, facts: &BlockerFacts<'_>) -> BlockerDecision {
    let decision = |verdict, why: String| BlockerDecision { verdict, why };

    if facts.present {
        return if facts.merged {
            decision(BlockerVerdict::Merged, format!("{name} merged"))
        } else {
            decision(BlockerVerdict::Wait, format!("{name} is still open"))
        };
    }
    let since = parse_utc(facts.since);
    // a record from before the block belongs to an older workspace of that name (an unreadable `since` keeps every record)
    let removal = facts.cleanups.iter().rev().find(|record| {
        record.ws == name
            && record.outcome == CleanupOutcome::Removed
            && since.is_none_or(|began| record.at_ms >= began)
    });

    match removal {
        Some(record) if record.cause == CleanupCause::Merged => decision(
            BlockerVerdict::Merged,
            format!("{name} merged and was cleaned up"),
        ),
        Some(record) => decision(
            BlockerVerdict::Gone,
            format!(
                "{name} was removed ({}) without merging",
                record.cause.as_str()
            ),
        ),
        None => decision(
            BlockerVerdict::Gone,
            format!("{name} is gone and no merge was recorded"),
        ),
    }
}

/// What `blocker` is called in a message: the workspace, then its branch, repo and PR when the block recorded them.
fn describe(blocker: &WorkspaceBlocker) -> String {
    let Some(branch) = blocker.branch.as_deref().filter(|name| !name.is_empty()) else {
        return blocker.ws.clone();
    };
    let repo = blocker
        .repo
        .as_deref()
        .filter(|name| !name.is_empty())
        .map_or_else(String::new, |name| format!("{name}:"));
    let pr = blocker
        .pr
        .filter(|number| *number > 0)
        .map_or_else(String::new, |number| format!(" #{number}"));

    format!("{} ({repo}{branch}{pr})", blocker.ws)
}

/// What the thawed workspace's agent is told when its blocker merged.
#[must_use]
pub fn merged_prompt(blocker: &WorkspaceBlocker) -> String {
    format!(
        "The workspace you were blocked on, {}, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.",
        describe(blocker)
    )
}
