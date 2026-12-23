//! What the watch does with a workspace blocked on a PR (the deleted `src/block-pr.ts`).

use std::collections::BTreeMap;

use ob_gh::GhItem;
use ob_proto::state::{BlockSeen, Blocked, PrBlocker, State, Workspace};
use serde::Serialize;

/// What the watch does with a workspace blocked on a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockVerdict {
    /// Still open, with nothing new to report: keep waiting.
    Wait,
    /// Merged: thaw the workspace to carry on.
    Merged,
    /// Its CI failed or it conflicts on a head the block had not seen: thaw the workspace to decide what to do.
    Changed,
    /// Closed without merging, or not found: surface it, thaw nothing.
    Gone,
}

/// A verdict and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrBlockDecision {
    /// What to do.
    pub verdict: BlockVerdict,
    /// Why, as logged.
    pub why: String,
    /// What changed on the PR, for `Changed`: "its CI failed", "it has a merge conflict".
    pub changes: Vec<&'static str>,
}

/// One read of a blocking PR.
#[derive(Debug, Clone, Copy)]
pub enum BlockRead<'a> {
    /// The read failed, or the reply did not show this number.
    Unread,
    /// GitHub has no such PR.
    Missing,
    /// The PR.
    Item(&'a GhItem),
}

/// `owner/name#n`.
#[must_use]
pub fn describe_blocker(blocker: &PrBlocker) -> String {
    format!("{}#{}", blocker.slug, blocker.pr)
}

/// The head of `item` with failed CI and the head with a conflict, as `Blocked.seen` records them.
#[must_use]
pub fn seen_of(item: &GhItem) -> BlockSeen {
    let head = item.head_sha.clone().unwrap_or_default();
    BlockSeen {
        ci: matches!(item.checks.as_deref(), Some("FAILURE" | "ERROR")).then(|| head.clone()),
        conflict: (item.mergeable.as_deref() == Some("CONFLICTING")).then_some(head),
        extra: ob_proto::Extra::new(),
    }
}

/// Decide one workspace blocked on a PR, from its read.
#[must_use]
pub fn pr_block_verdict(
    blocker: &PrBlocker,
    seen: Option<&BlockSeen>,
    read: BlockRead<'_>,
) -> PrBlockDecision {
    let name = describe_blocker(blocker);
    let plain = |verdict, why: String| PrBlockDecision {
        verdict,
        why,
        changes: Vec::new(),
    };
    let item = match read {
        BlockRead::Unread => {
            return plain(BlockVerdict::Wait, format!("{name} could not be read"));
        }
        BlockRead::Missing => {
            return plain(BlockVerdict::Gone, format!("{name} does not exist"));
        }
        BlockRead::Item(item) => item,
    };
    match item.state.as_str() {
        "MERGED" => return plain(BlockVerdict::Merged, format!("{name} merged")),
        "OPEN" => {}
        _ => {
            return plain(
                BlockVerdict::Gone,
                format!("{name} was closed without merging"),
            );
        }
    }
    let now = seen_of(item);
    let changes: Vec<&'static str> = [
        now.ci
            .as_ref()
            .filter(|ci| Some(*ci) != seen.and_then(|seen| seen.ci.as_ref()))
            .map(|_| "its CI failed"),
        now.conflict
            .as_ref()
            .filter(|current| Some(*current) != seen.and_then(|seen| seen.conflict.as_ref()))
            .map(|_| "it has a merge conflict"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if changes.is_empty() {
        plain(BlockVerdict::Wait, format!("{name} is still open"))
    } else {
        PrBlockDecision {
            verdict: BlockVerdict::Changed,
            why: format!("{name}: {}", changes.join(" and ")),
            changes,
        }
    }
}

fn is_slug(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    };
    text.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// `owner/name#n` or a GitHub PR URL as a PR blocker; `None` when it is neither.
#[must_use]
pub fn parse_pr_blocker(text: &str) -> Option<PrBlocker> {
    let (slug, number) = text.split_once('#').or_else(|| {
        let rest = text.strip_prefix("https://github.com/")?;
        let (slug, pull) = rest.split_once("/pull/")?;
        Some((slug, pull.strip_suffix('/').unwrap_or(pull)))
    })?;
    let pr: u64 = number
        .chars()
        .all(|ch| ch.is_ascii_digit())
        .then(|| number.parse().ok())
        .flatten()
        .filter(|num| *num > 0)?;
    is_slug(slug).then(|| PrBlocker {
        slug: slug.to_owned(),
        pr,
        extra: ob_proto::Extra::new(),
    })
}

/// Why `ws` cannot be blocked on a PR; `None` when it can. `removing` says whether a workspace is being removed.
pub fn pr_block_refusal(
    state: &State,
    ws: &str,
    removing: impl Fn(&Workspace) -> bool,
) -> Option<String> {
    let Some(workspace) = state.workspaces.get(ws) else {
        return Some(format!("no workspace '{ws}'"));
    };
    if ws.starts_with('@') {
        return Some("an orchestration tab can neither be blocked nor block".into());
    }
    if let Some(ice) = &workspace.iceboxed {
        let what = if ice.blocked.is_some() {
            "blocked"
        } else {
            "iceboxed"
        };
        return Some(format!("{ws} is already {what}"));
    }
    removing(workspace).then(|| format!("{ws} is being removed"))
}

/// The handoff's next line for a workspace blocked on `b`.
#[must_use]
pub fn pr_blocked_next(blocker: &PrBlocker) -> String {
    format!(
        "You are blocked on {}; overbridge's watch thaws you when it merges, or when its CI fails or it conflicts. If you were thawed by hand, check its state, then carry on",
        describe_blocker(blocker)
    )
}

/// The task a workspace gets when its blocker merged.
#[must_use]
pub fn pr_merged_prompt(blocker: &PrBlocker) -> String {
    format!(
        "The PR you were blocked on, {}, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.",
        describe_blocker(blocker)
    )
}

/// The task a workspace gets when its blocker's CI failed or it conflicts.
#[must_use]
pub fn pr_changed_prompt(blocker: &PrBlocker, changes: &[&str]) -> String {
    let name = describe_blocker(blocker);
    format!(
        "You were blocked on {name}, and {}. It is not yours to fix. Decide whether your work still waits on it: if it does, block on it again (the `block` tool with `on-pr` {name}) and stop; if not, carry on.",
        changes.join(" and ")
    )
}

/// What the shell does for one blocked workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockEffect {
    /// Nothing.
    None,
    /// Thaw the workspace with this task.
    Thaw(String),
    /// Record that the blocker went without merging.
    Gone(String),
}

/// One blocked workspace's verdict and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockAction {
    /// The workspace.
    pub ws: String,
    /// The verdict.
    pub verdict: BlockVerdict,
    /// What the shell does.
    pub effect: BlockEffect,
    /// The line to log, if any.
    pub log: Option<String>,
}

/// Each workspace blocked on a PR, with its block; one being removed or whose blocker already went is left out.
pub fn pr_blocked(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
) -> Vec<(&str, &Blocked, &PrBlocker)> {
    state
        .workspaces
        .iter()
        .filter(|(_, workspace)| !removing(workspace))
        .filter_map(|(ws, workspace)| {
            let blocked = workspace.iceboxed.as_ref()?.blocked.as_ref()?;
            let on_pr = blocked.on_pr.as_ref().filter(|_| blocked.gone.is_none())?;
            Some((ws.as_str(), blocked, on_pr))
        })
        .collect()
}

/// Reads by lowercased slug, then PR number: `None` for a number GitHub has none of. A slug whose read failed is absent,
/// and so is a number the reply did not show.
pub type BlockReads = BTreeMap<String, BTreeMap<u64, Option<GhItem>>>;

/// Decide each workspace blocked on a PR.
///
/// Thaw the ones whose PR merged or changed, surface the ones whose PR closed.
/// The shell reads each repo once, runs the effects and logs; one workspace's failure never stops the rest.
pub fn block_actions(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    reads: &BlockReads,
) -> Vec<BlockAction> {
    pr_blocked(state, removing)
        .into_iter()
        .map(|(ws, blocked, on_pr)| {
            let read = reads
                .get(&on_pr.slug.to_lowercase())
                .and_then(|by_pr| by_pr.get(&on_pr.pr))
                .map_or(BlockRead::Unread, |item| {
                    item.as_ref().map_or(BlockRead::Missing, BlockRead::Item)
                });
            let PrBlockDecision {
                verdict,
                why,
                changes,
            } = pr_block_verdict(on_pr, blocked.seen.as_ref(), read);
            let (effect, log) = match verdict {
                BlockVerdict::Merged => (
                    BlockEffect::Thaw(pr_merged_prompt(on_pr)),
                    Some(format!("thawed {ws}: {why}")),
                ),
                BlockVerdict::Changed => (
                    BlockEffect::Thaw(pr_changed_prompt(on_pr, &changes)),
                    Some(format!("thawed {ws}: {why}")),
                ),
                BlockVerdict::Gone => (
                    BlockEffect::Gone(why.clone()),
                    Some(format!(
                        "{ws} stays frozen: {why}; `overbridge thaw {ws}` or block it on something else"
                    )),
                ),
                BlockVerdict::Wait => (BlockEffect::None, None),
            };
            BlockAction {
                ws: ws.to_owned(),
                verdict,
                effect,
                log,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_gh::ItemKind;
    use ob_proto::state::Iceboxed;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn on(slug: &str, pr: u64) -> PrBlocker {
        PrBlocker {
            slug: slug.into(),
            pr,
            extra: ob_proto::Extra::new(),
        }
    }

    fn item(state: &str, checks: Option<&str>, mergeable: Option<&str>, head: &str) -> GhItem {
        GhItem {
            number: 5,
            kind: ItemKind::Pr,
            repo: "o/r".into(),
            title: "t".into(),
            state: state.into(),
            url: "u".into(),
            labels: vec![],
            author: None,
            updated_at: None,
            closed_at: None,
            merged_at: None,
            body: None,
            is_draft: None,
            head: None,
            base: None,
            head_sha: Some(head.into()),
            mergeable: mergeable.map(str::to_owned),
            merge_state_status: None,
            review_decision: None,
            checks: checks.map(str::to_owned),
            unresolved: None,
            closes: None,
            closed_by: None,
            comments: None,
            comment_count: None,
            complete: true,
        }
    }

    fn seen(ci: Option<&str>, conflict: Option<&str>) -> BlockSeen {
        BlockSeen {
            ci: ci.map(str::to_owned),
            conflict: conflict.map(str::to_owned),
            extra: ob_proto::Extra::new(),
        }
    }

    #[rstest]
    #[case::unread(None, None, BlockVerdict::Wait, "o/r#5 could not be read")]
    #[case::missing(
        Some(Err(())),
        None,
        BlockVerdict::Gone,
        "o/r#5 does not exist"
    )]
    #[case::merged(
        Some(Ok(item("MERGED", None, None, "h1"))),
        None,
        BlockVerdict::Merged,
        "o/r#5 merged"
    )]
    #[case::closed(
        Some(Ok(item("CLOSED", None, None, "h1"))),
        None,
        BlockVerdict::Gone,
        "o/r#5 was closed without merging"
    )]
    #[case::quiet(
        Some(Ok(item("OPEN", Some("SUCCESS"), Some("MERGEABLE"), "h1"))),
        None,
        BlockVerdict::Wait,
        "o/r#5 is still open"
    )]
    #[case::new_ci_failure(
        Some(Ok(item("OPEN", Some("FAILURE"), None, "h2"))),
        Some(seen(Some("h1"), None)),
        BlockVerdict::Changed,
        "o/r#5: its CI failed"
    )]
    #[case::ci_failure_already_seen(
        Some(Ok(item("OPEN", Some("FAILURE"), None, "h1"))),
        Some(seen(Some("h1"), None)),
        BlockVerdict::Wait,
        "o/r#5 is still open"
    )]
    #[case::both_new(
        Some(Ok(item("OPEN", Some("ERROR"), Some("CONFLICTING"), "h2"))),
        None,
        BlockVerdict::Changed,
        "o/r#5: its CI failed and it has a merge conflict"
    )]
    fn verdicts(
        #[case] read: Option<Result<GhItem, ()>>,
        #[case] seen: Option<BlockSeen>,
        #[case] verdict: BlockVerdict,
        #[case] why: &str,
    ) {
        let blocker = on("o/r", 5);
        let read = match &read {
            None => BlockRead::Unread,
            Some(Err(())) => BlockRead::Missing,
            Some(Ok(item)) => BlockRead::Item(item),
        };
        let got = pr_block_verdict(&blocker, seen.as_ref(), read);
        assert_eq!((got.verdict, got.why.as_str()), (verdict, why));
    }

    #[rstest]
    #[case("owner/name#12", Some(("owner/name", 12)))]
    #[case("https://github.com/owner/name/pull/12", Some(("owner/name", 12)))]
    #[case("https://github.com/owner/name/pull/12/", Some(("owner/name", 12)))]
    #[case("owner/name#0", None)]
    #[case("owner/name#", None)]
    #[case("owner/name#1x", None)]
    #[case("owner#1", None)]
    #[case("a/b/c#1", None)]
    #[case("https://github.com/owner/name/issues/12", None)]
    #[case("12", None)]
    fn parses_blockers(#[case] text: &str, #[case] want: Option<(&str, u64)>) {
        assert_eq!(
            parse_pr_blocker(text).map(|blocker| (blocker.slug, blocker.pr)),
            want.map(|(seen, part)| (seen.to_owned(), part))
        );
    }

    fn state_with(blocked: &[(&str, Option<Blocked>)]) -> State {
        let workspace = |blocked: Option<Blocked>| Workspace {
            created: None,
            local_review: None,
            cleanup: None,
            admin: None,
            review: None,
            repos: BTreeMap::new(),
            removing: None,
            remove_error: None,
            remove_error_at: None,
            remove_failures: None,
            removal_blocked: None,
            marked_for_removal: None,
            iceboxed: Some(Iceboxed {
                since: "2026-12-01T00:00:00.000Z".into(),
                handoff: None,
                dropped: None,
                reason: None,
                blocked,
                extra: ob_proto::Extra::new(),
            }),
            agent: None,
            launch: None,
            zero_comments: None,
            lsp: None,
            tasks: Vec::new(),
            extra: ob_proto::Extra::new(),
        };
        State {
            version: 1,
            workspaces: blocked
                .iter()
                .map(|(ws, blocker)| ((*ws).to_owned(), workspace(blocker.clone())))
                .collect(),
            watching: None,
            watch_at: None,
            watch_pid: None,
            unwatched: None,
            watch_since: None,
            merge_sweep_at: None,
            review_dismissed: None,
            cleanups: None,
            nudges: None,
            main_fix: None,
            extra: ob_proto::Extra::new(),
        }
    }

    fn blocked_on(slug: &str, pr: u64, seen: Option<BlockSeen>) -> Blocked {
        Blocked {
            on: None,
            on_pr: Some(on(slug, pr)),
            gone: None,
            seen,
            extra: ob_proto::Extra::new(),
        }
    }

    #[test]
    fn actions_thaw_merged_and_changed_and_surface_the_gone() {
        let state = state_with(&[
            ("a-merged", Some(blocked_on("O/R", 1, None))),
            (
                "b-changed",
                Some(blocked_on("o/r", 2, Some(seen(None, None)))),
            ),
            ("c-gone", Some(blocked_on("o/r", 3, None))),
            ("d-waiting", Some(blocked_on("o/r", 4, None))),
            ("e-unread", Some(blocked_on("o/other", 5, None))),
            (
                "f-already-gone",
                Some(Blocked {
                    gone: Some(ob_proto::state::BlockGone {
                        at: "t".into(),
                        why: "w".into(),
                        extra: ob_proto::Extra::new(),
                    }),
                    ..blocked_on("o/r", 1, None)
                }),
            ),
            (
                "g-workspace-block",
                Some(Blocked {
                    on_pr: None,
                    ..blocked_on("o/r", 1, None)
                }),
            ),
            ("h-frozen", None),
        ]);
        let reads: BlockReads = BTreeMap::from([(
            "o/r".to_owned(),
            BTreeMap::from([
                (1, Some(item("MERGED", None, None, "h"))),
                (2, Some(item("OPEN", Some("FAILURE"), None, "h"))),
                (3, None),
                (4, Some(item("OPEN", Some("SUCCESS"), None, "h"))),
            ]),
        )]);
        let got = block_actions(&state, |_| false, &reads);
        assert_eq!(
            got.iter()
                .map(|action| (action.ws.as_str(), action.verdict))
                .collect::<Vec<_>>(),
            [
                ("a-merged", BlockVerdict::Merged),
                ("b-changed", BlockVerdict::Changed),
                ("c-gone", BlockVerdict::Gone),
                ("d-waiting", BlockVerdict::Wait),
                ("e-unread", BlockVerdict::Wait),
            ]
        );
        assert_eq!(
            got.iter().map(|action| action.effect.clone()).collect::<Vec<_>>(),
            [
                BlockEffect::Thaw("The PR you were blocked on, O/R#1, has merged. Merge the latest default branch into your branch, then carry on with the work you were waiting to do.".into()),
                BlockEffect::Thaw("You were blocked on o/r#2, and its CI failed. It is not yours to fix. Decide whether your work still waits on it: if it does, block on it again (the `block` tool with `on-pr` o/r#2) and stop; if not, carry on.".into()),
                BlockEffect::Gone("o/r#3 does not exist".into()),
                BlockEffect::None,
                BlockEffect::None,
            ]
        );
        assert_eq!(
            got.iter()
                .filter_map(|action| action.log.as_deref())
                .collect::<Vec<_>>(),
            [
                "thawed a-merged: O/R#1 merged",
                "thawed b-changed: o/r#2: its CI failed",
                "c-gone stays frozen: o/r#3 does not exist; `overbridge thaw c-gone` or block it on something else",
            ]
        );
    }

    #[test]
    fn a_workspace_being_removed_is_left_alone() {
        let state = state_with(&[("a", Some(blocked_on("o/r", 1, None)))]);
        assert_eq!(block_actions(&state, |_| true, &BTreeMap::new()), []);
    }

    #[test]
    fn refusals() {
        let mut state = state_with(&[
            ("blocked", Some(blocked_on("o/r", 1, None))),
            ("frozen", None),
        ]);
        let mut free = state_with(&[("free", None)]);
        free.workspaces
            .entry("free".into())
            .and_modify(|workspace| workspace.iceboxed = None);
        state.workspaces.extend(free.workspaces);
        state
            .workspaces
            .insert("@prs".into(), state.workspaces["free"].clone());
        let none = |_: &Workspace| false;
        let want = |ws: &str, removing: bool| pr_block_refusal(&state, ws, |_| removing);
        assert_eq!(want("nope", false).as_deref(), Some("no workspace 'nope'"));
        assert_eq!(
            want("@prs", false).as_deref(),
            Some("an orchestration tab can neither be blocked nor block")
        );
        assert_eq!(
            want("blocked", false).as_deref(),
            Some("blocked is already blocked")
        );
        assert_eq!(
            want("frozen", false).as_deref(),
            Some("frozen is already iceboxed")
        );
        assert_eq!(want("free", true).as_deref(), Some("free is being removed"));
        assert_eq!(pr_block_refusal(&state, "free", none), None);
    }
}
