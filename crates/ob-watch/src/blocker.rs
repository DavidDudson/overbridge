use std::collections::BTreeMap;

use ob_gh::GhItem;
use ob_ids::{GithubTarget, GithubUrl};
use ob_proto::state::{BlockSeen, Blocked, PrBlocker, State, Workspace};
use ob_time::parse_utc;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockVerdict {
    Wait,
    Merged,
    /// CI failed or conflict on a head the block had not seen.
    Changed,
    /// Closed unmerged or not found: surface, thaw nothing.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrBlockDecision {
    pub verdict: BlockVerdict,
    pub why: String,
    /// E.g. "its CI failed", "it has a merge conflict".
    pub changes: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub enum BlockRead<'a> {
    /// Read failed, or the reply omitted the number.
    Unread,
    Missing,
    Item(&'a GhItem),
}

/// `owner/name#n`.
#[must_use]
pub fn describe_blocker(blocker: &PrBlocker) -> String {
    format!("{}#{}", blocker.slug, blocker.pr)
}

/// The head with failed CI and the head with a conflict, as `Blocked.seen` records them.
#[must_use]
pub fn seen_of(item: &GhItem) -> BlockSeen {
    let head = item.head_sha.clone().unwrap_or_default();
    BlockSeen {
        ci: matches!(item.checks.as_deref(), Some("FAILURE" | "ERROR")).then(|| head.clone()),
        conflict: (item.mergeable.as_deref() == Some("CONFLICTING")).then_some(head),
        extra: ob_proto::Extra::new(),
    }
}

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

/// `owner/name#n` or a GitHub PR URL.
#[must_use]
pub fn parse_pr_blocker(text: &str) -> Option<PrBlocker> {
    let Some((slug, number)) = text.split_once('#') else {
        let url = text
            .parse::<GithubUrl>()
            .ok()
            .filter(GithubUrl::ends_at_number)?;
        let GithubTarget::Pull(pr) = url.target() else {
            return None;
        };
        return Some(PrBlocker {
            slug: url.repo().to_string(),
            pr: u64::from(pr),
            extra: ob_proto::Extra::new(),
        });
    };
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

/// `removing` says whether a workspace is being removed.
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

/// The handoff's next line.
#[must_use]
pub fn pr_blocked_next(blocker: &PrBlocker) -> String {
    format!(
        "You are blocked on {}. overbridge's watch thaws you when it merges, fails CI or conflicts. If you were thawed by hand, check its state. Then continue",
        describe_blocker(blocker)
    )
}

#[must_use]
pub fn pr_merged_prompt(blocker: &PrBlocker) -> String {
    format!(
        "The PR that blocked you, {}, merged. Merge the latest default branch into your branch. Then continue your work.",
        describe_blocker(blocker)
    )
}

#[must_use]
pub fn pr_changed_prompt(blocker: &PrBlocker, changes: &[&str]) -> String {
    let name = describe_blocker(blocker);
    format!(
        "You were blocked on {name}, and {}. Do not fix it, because it is not yours. If your work still waits on it, block on it again (the `block` tool with `on-pr` {name}) and stop. If not, continue.",
        changes.join(" and ")
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockEffect {
    None,
    /// Thaw with this task.
    Thaw(String),
    Gone(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockAction {
    pub ws: String,
    pub verdict: BlockVerdict,
    pub effect: BlockEffect,
    pub log: Option<String>,
}

/// A `--on` blocker reads as gone for a moment while its removal logs the merge.
const REMOVED_GRACE_MS: u64 = 120_000;

/// A blocked workspace whose blocker went without merging, to be told so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoneBlock {
    pub ws: String,
    /// Stable per blocker, so it is delivered once.
    pub id: String,
    pub why: String,
}

impl GoneBlock {
    #[must_use]
    pub fn prompt(&self) -> String {
        format!(
            "What you were blocked on can no longer happen: {}. If your work still waits on something, block on it or register it with the `wait` tool, and stop. If not, continue.",
            self.why
        )
    }
}

pub fn gone_blocks(
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    now_ms: u64,
) -> impl Iterator<Item = GoneBlock> {
    state
        .workspaces
        .iter()
        .filter(move |(_, workspace)| !removing(workspace))
        .filter_map(move |(ws, workspace)| {
            let blocked = workspace.iceboxed.as_ref()?.blocked.as_ref()?;
            let gone = blocked.gone.as_ref()?;
            let settled = blocked.on_pr.is_some()
                || parse_utc(&gone.at)
                    .is_some_and(|at| now_ms.saturating_sub(at) >= REMOVED_GRACE_MS);

            settled.then(|| GoneBlock {
                ws: ws.clone(),
                id: format!("gone:{}", gone.at),
                why: gone.why.clone(),
            })
        })
}

/// Skips workspaces being removed or whose blocker already went.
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

/// By lowercased slug, then PR number: `None` when GitHub has none. Failed or unshown reads are absent.
pub type BlockReads = BTreeMap<String, BTreeMap<u64, Option<GhItem>>>;

/// The shell reads each repo once; one workspace's failure never stops the rest.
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
                        "{ws} stays iceboxed: {why}. Run `overbridge thaw {ws}` or block it on something else"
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
            parent: None,
            sub_issues: None,
            blocked_by: None,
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
            review_comments: None,
            closes: None,
            closed_by: None,
            comments: None,
            comment_count: None,
            assignees: None,
            milestone: None,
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
            waits: None,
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
            armada: None,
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
                BlockEffect::Thaw("The PR that blocked you, O/R#1, merged. Merge the latest default branch into your branch. Then continue your work.".into()),
                BlockEffect::Thaw("You were blocked on o/r#2, and its CI failed. Do not fix it, because it is not yours. If your work still waits on it, block on it again (the `block` tool with `on-pr` o/r#2) and stop. If not, continue.".into()),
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
                "c-gone stays iceboxed: o/r#3 does not exist. Run `overbridge thaw c-gone` or block it on something else",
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

    #[rstest]
    #[case::just_removed(60_000, 0)]
    #[case::settled(120_000, 1)]
    fn a_removed_workspace_blocker_is_told_once_it_settles(
        #[case] now: u64,
        #[case] expected: usize,
    ) {
        let blocked = Blocked {
            on_pr: None,
            gone: Some(ob_proto::state::BlockGone {
                at: "1970-01-01T00:00:00Z".into(),
                why: "removed".into(),
                extra: ob_proto::Extra::new(),
            }),
            ..blocked_on("o/r", 1, None)
        };
        let state = state_with(&[("a", Some(blocked))]);

        assert_eq!(gone_blocks(&state, |_| false, now).count(), expected);
    }
}
