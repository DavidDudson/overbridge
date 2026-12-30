//! The sidebar group of a workspace, from its card: the one source of the list order.

use serde::{Deserialize, Serialize};

use crate::registry::Override;

/// A run of groups the sidebar divides into, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Block {
    /// Waits on the user.
    NeedsYou,
    /// Something is running or queued.
    Active,
    /// At rest.
    Quiet,
    /// Resumes by itself.
    Paused,
    /// Waits for a local review.
    LocalReview,
    /// Iceboxed.
    Frozen,
}

impl Block {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs you",
            Self::Active => "active",
            Self::Quiet => "quiet",
            Self::Paused => "paused",
            Self::LocalReview => "local review",
            Self::Frozen => "iceboxed",
        }
    }
}

/// A group of the sidebar, in list order: the variant order is the precedence when a workspace is in two states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Group {
    CommentProposals,
    WaitingForInput,
    PlanToApprove,
    Requests,
    Stuck,
    ReviewReady,
    CiFailing,
    Conflict,
    ChangesRequested,
    BurningTokens,
    WaitingOnChecks,
    WaitingOnCi,
    WaitingOnOthers,
    Idle,
    Done,
    Paused,
    LocalReview,
    Iceboxed,
}

impl Group {
    /// Every group in list order.
    pub const ALL: [Self; 18] = [
        Self::CommentProposals,
        Self::WaitingForInput,
        Self::PlanToApprove,
        Self::Requests,
        Self::Stuck,
        Self::ReviewReady,
        Self::CiFailing,
        Self::Conflict,
        Self::ChangesRequested,
        Self::BurningTokens,
        Self::WaitingOnChecks,
        Self::WaitingOnCi,
        Self::WaitingOnOthers,
        Self::Idle,
        Self::Done,
        Self::Paused,
        Self::LocalReview,
        Self::Iceboxed,
    ];

    /// The id the wire and the collapse file carry.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::CommentProposals => "comment-proposals",
            Self::WaitingForInput => "waiting-for-input",
            Self::PlanToApprove => "plan-to-approve",
            Self::Requests => "requests",
            Self::Stuck => "stuck",
            Self::ReviewReady => "review-ready",
            Self::CiFailing => "ci-failing",
            Self::Conflict => "conflict",
            Self::ChangesRequested => "changes-requested",
            Self::BurningTokens => "burning-tokens",
            Self::WaitingOnChecks => "waiting-on-checks",
            Self::WaitingOnCi => "waiting-on-ci",
            Self::WaitingOnOthers => "waiting-on-others",
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Paused => "paused",
            Self::LocalReview => "local-review",
            Self::Iceboxed => "iceboxed",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|group| group.key() == key)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CommentProposals => "Comment proposals",
            Self::WaitingForInput => "Needs input",
            Self::PlanToApprove => "Plan to approve",
            Self::Requests => "Requests",
            Self::Stuck => "Stuck",
            Self::ReviewReady => "Review ready",
            Self::CiFailing => "CI failing",
            Self::Conflict => "Conflict",
            Self::ChangesRequested => "Changes requested",
            Self::BurningTokens => "Working",
            Self::WaitingOnChecks => "Waiting on checks",
            Self::WaitingOnCi => "Waiting on CI",
            Self::WaitingOnOthers => "Waiting on others",
            Self::Idle => "Idle",
            Self::Done => "Done",
            Self::Paused => "Paused",
            Self::LocalReview => "Local review",
            Self::Iceboxed => "Iceboxed",
        }
    }

    /// What the `state.rows` entries naming the group's head row set, as `(label, color)`; none when they set
    /// neither. A head names no count, so a label's `{count}` and `{s}` are dropped.
    #[must_use]
    pub fn restyled(self, rows: &[Override]) -> Option<(Option<String>, Option<String>)> {
        let named = || rows.iter().rev().filter(|row| row.key == self.look());
        let label = named().find_map(|row| row.label.as_ref()).map(|label| {
            let text = label.replace("{count}", "").replace("{s}", "");

            text.split_whitespace().collect::<Vec<_>>().join(" ")
        });
        let label = label.filter(|text| !text.is_empty());
        let color = named().find_map(|row| row.color.clone());

        (label.is_some() || color.is_some()).then_some((label, color))
    }

    /// The registry row whose glyph and colour head the group.
    #[must_use]
    pub const fn look(self) -> &'static str {
        match self {
            Self::CommentProposals => "pending.comments",
            Self::WaitingForInput => "pending.question",
            Self::PlanToApprove => "pending.plan",
            Self::Requests => "pending.request",
            Self::Stuck => "pending.stuck",
            Self::ReviewReady => "pending.review",
            Self::CiFailing => "failure.ci",
            Self::Conflict => "failure.conflict",
            Self::ChangesRequested => "failure.changes",
            Self::BurningTokens => "run.working",
            Self::WaitingOnChecks => "wait.check",
            Self::WaitingOnCi => "run.ci",
            Self::WaitingOnOthers => "wait.reviewer",
            Self::Idle => "rest.idle",
            Self::Done => "rest.merged",
            Self::Paused | Self::LocalReview | Self::Iceboxed => "rest.paused",
        }
    }

    /// Whether a workspace in this group waits on the user. A logged-out one is paused, as it
    /// resumes by itself, yet only the user can `/login`.
    #[must_use]
    pub fn waits_on_user(self, logged_out: bool) -> bool {
        self.block() == Block::NeedsYou || (logged_out && self == Self::Paused)
    }

    /// The block the group is in.
    #[must_use]
    pub const fn block(self) -> Block {
        match self {
            Self::CommentProposals
            | Self::WaitingForInput
            | Self::PlanToApprove
            | Self::Requests
            | Self::Stuck
            | Self::ReviewReady
            | Self::CiFailing
            | Self::Conflict
            | Self::ChangesRequested => Block::NeedsYou,
            Self::BurningTokens
            | Self::WaitingOnChecks
            | Self::WaitingOnCi
            | Self::WaitingOnOthers => Block::Active,
            Self::Idle | Self::Done => Block::Quiet,
            Self::Paused => Block::Paused,
            Self::LocalReview => Block::LocalReview,
            Self::Iceboxed => Block::Frozen,
        }
    }
}

/// Why a workspace is set aside, if it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Held {
    #[default]
    No,
    /// Only a person revives it.
    Iceboxed,
    /// Held or waiting, and resumes by itself.
    Paused,
    LocalReview,
}

/// What the grouping reads of one workspace.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupFacts<'a> {
    /// The card headline's registry key, such as `run.working`; empty when the server sent no card.
    pub headline: &'a str,
    /// Each pending kind (`comment-approval`, `permission`, ...) with the epoch ms its first item
    /// appeared, plus `checks` while local checks are queued or running.
    pub pending: &'a [(&'a str, u64)],
    /// When the headline began, epoch ms, for a group with no pending item.
    pub since: Option<u64>,
    pub held: Held,
    pub removing: bool,
    /// The agent marked the workspace ready for cleanup.
    pub cleanup_marked: bool,
}

/// Where a workspace sorts: its group, then how long it has waited (oldest first, none last). Callers break ties by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    pub group: Group,
    pub since: u64,
}

/// The head of the review environments, which have no group and are listed after every one.
pub const REVIEWS: &str = "Reviews";

/// What a sidebar knows of a workspace beyond its card.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    /// A failed or blocked removal, unsaved work, or a stalled stop.
    pub stuck: bool,
    /// A check is queued or running.
    pub checks: bool,
    pub review_to_read: bool,
}

impl Flags {
    /// The pending items these add to [`GroupFacts::pending`], each as old as `since`.
    pub fn pending<'a>(self, since: u64) -> impl Iterator<Item = (&'a str, u64)> {
        [
            (self.stuck, "stuck-failure"),
            (self.checks, "checks"),
            (self.review_to_read, "review-to-read"),
        ]
        .into_iter()
        .filter_map(move |(set, kind)| set.then_some((kind, since)))
    }
}

fn has(facts: &GroupFacts<'_>, kinds: &[&str]) -> bool {
    facts.pending.iter().any(|(kind, _)| kinds.contains(kind))
}

/// The check a busy agent's running call waits on: `lint` of `checking:lint`.
#[must_use]
pub fn check_name(action: Option<&str>) -> Option<&str> {
    action?.strip_prefix("checking:")
}

/// The headline of a busy agent when there is no card to read it from.
#[must_use]
pub fn busy_headline(action: Option<&str>) -> &'static str {
    if check_name(action).is_some() {
        "run.check"
    } else {
        "run.working"
    }
}

/// The group of a workspace. Iceboxed and removing override all. An open pending item then outranks
/// the headline, so comment proposals sit in `CommentProposals` while the agent works.
#[must_use]
pub fn group_of(facts: &GroupFacts<'_>) -> Group {
    let held = [
        (facts.held == Held::Iceboxed, Group::Iceboxed),
        (facts.held == Held::LocalReview, Group::LocalReview),
        (facts.held == Held::Paused, Group::Paused),
    ];

    if let Some((_, group)) = held.into_iter().find(|(set, _)| *set) {
        return group;
    }

    if facts.removing {
        return Group::Done;
    }
    // nothing runs until the user logs in, and it resumes by itself then
    if facts.headline == "pending.login" || has(facts, &["login"]) {
        return Group::Paused;
    }

    let table: [(&[&str], Group); 6] = [
        (&["comment-approval"], Group::CommentProposals),
        (&["permission", "question"], Group::WaitingForInput),
        (&["plan-approval"], Group::PlanToApprove),
        (&["request"], Group::Requests),
        (&["stuck-failure"], Group::Stuck),
        (&["review-to-read"], Group::ReviewReady),
    ];
    let by_pending = table.into_iter().find(|(kinds, _)| has(facts, kinds));

    if let Some((_, group)) = by_pending {
        return group;
    }

    match facts.headline {
        "pending.comments" => Group::CommentProposals,
        "pending.permission" | "pending.question" => Group::WaitingForInput,
        "pending.plan" => Group::PlanToApprove,
        "pending.request" => Group::Requests,
        "pending.stuck" | "failure.unsaved" => Group::Stuck,
        "failure.ci" => Group::CiFailing,
        "failure.conflict" => Group::Conflict,
        // a queued or running check is activity, which outranks requested changes
        "failure.changes" if !has(facts, &["checks"]) => Group::ChangesRequested,
        "pending.review" | "ready.mergeable" => Group::ReviewReady,
        // only Claude itself working burns tokens: these mean it stopped or is blocked on a check
        "wait.check" | "run.check" => Group::WaitingOnChecks,
        "run.working" => Group::BurningTokens,
        key if key.starts_with("fixing.") => Group::BurningTokens,
        _ if has(facts, &["checks"]) => Group::WaitingOnChecks,
        // a local check holds a slot here, so it outranks CI
        "wait.ci" | "run.ci" => Group::WaitingOnCi,
        key if key.starts_with("wait.") || key.starts_with("run.") => Group::WaitingOnOthers,
        "rest.merged" | "rest.closed" => Group::Done,
        _ if facts.cleanup_marked => Group::Done,
        _ => Group::Idle,
    }
}

/// The rank of a workspace: its group and, for a pending group, the oldest pending item; else when its headline began.
#[must_use]
pub fn rank_of(facts: &GroupFacts<'_>) -> Rank {
    let group = group_of(facts);
    // `checks` does not wait on the user, so it sets no wait age
    let oldest = facts
        .pending
        .iter()
        .filter(|(kind, _)| *kind != "checks")
        .map(|(_, since)| *since)
        .min();
    let since = if group.block() == Block::NeedsYou {
        oldest.or(facts.since)
    } else {
        facts.since
    };

    Rank {
        group,
        since: since.unwrap_or(u64::MAX),
    }
}

/// The names of `items` in list order: by rank, then `names` (the caller's name rule). The one sort every sidebar uses.
#[must_use]
pub fn order<'a>(
    items: &[(&'a str, Rank)],
    names: impl Fn(&str, &str) -> std::cmp::Ordering,
) -> Vec<&'a str> {
    let mut sorted = items.to_vec();

    sorted.sort_by(|(left, one), (right, two)| one.cmp(two).then_with(|| names(left, right)));

    sorted.into_iter().map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    type Case<'a> = (&'a str, &'a [(&'a str, u64)], Group);

    fn facts<'a>(headline: &'a str, pending: &'a [(&'a str, u64)]) -> GroupFacts<'a> {
        GroupFacts {
            headline,
            pending,
            ..GroupFacts::default()
        }
    }

    #[test]
    fn a_group_is_restyled_by_what_its_row_sets_even_to_the_default() {
        let rows = [Override {
            key: "pending.comments".to_owned(),
            label: Some("{count} note{s} to read".to_owned()),
            color: Some("yellow".to_owned()),
            glyph: None,
        }];

        assert_eq!(
            [
                Group::CommentProposals.restyled(&rows),
                Group::Idle.restyled(&rows),
            ],
            [
                Some((Some("note to read".to_owned()), Some("yellow".to_owned()))),
                None
            ]
        );
    }

    #[test]
    fn a_blank_label_keeps_the_default() {
        let rows = [Override {
            key: "rest.idle".to_owned(),
            label: Some(" {count} ".to_owned()),
            color: None,
            glyph: None,
        }];

        assert_eq!(Group::Idle.restyled(&rows), None);
    }

    #[test]
    fn a_state_lands_in_its_group() {
        let table: [Case<'_>; 25] = [
            ("pending.login", &[("login", 5)], Group::Paused),
            ("pending.login", &[], Group::Paused),
            ("pending.plan", &[], Group::PlanToApprove),
            (
                "run.working",
                &[("comment-approval", 5)],
                Group::CommentProposals,
            ),
            (
                "pending.question",
                &[("question", 5), ("request", 1)],
                Group::WaitingForInput,
            ),
            (
                "pending.permission",
                &[("permission", 5)],
                Group::WaitingForInput,
            ),
            (
                "pending.plan",
                &[("plan-approval", 5)],
                Group::PlanToApprove,
            ),
            ("pending.request", &[("request", 5)], Group::Requests),
            ("pending.stuck", &[("stuck-failure", 5)], Group::Stuck),
            ("failure.unsaved", &[], Group::Stuck),
            (
                "pending.review",
                &[("review-to-read", 5)],
                Group::ReviewReady,
            ),
            ("ready.mergeable", &[], Group::ReviewReady),
            ("failure.ci", &[], Group::CiFailing),
            ("failure.conflict", &[], Group::Conflict),
            ("failure.changes", &[], Group::ChangesRequested),
            ("fixing.ci", &[], Group::BurningTokens),
            ("wait.reviewer", &[], Group::WaitingOnOthers),
            ("wait.check", &[], Group::WaitingOnChecks),
            ("run.check", &[], Group::WaitingOnChecks),
            ("run.ci", &[], Group::WaitingOnCi),
            ("wait.ci", &[], Group::WaitingOnCi),
            ("run.background", &[], Group::WaitingOnOthers),
            ("run.review", &[], Group::WaitingOnOthers),
            ("rest.merged", &[], Group::Done),
            ("", &[], Group::Idle),
        ];

        for (headline, pending, want) in table {
            assert_eq!(group_of(&facts(headline, pending)), want, "{headline}");
        }
    }

    #[test]
    fn a_logged_out_paused_workspace_still_waits_on_the_user() {
        let table = [
            (Group::Paused, true, true),
            (Group::Paused, false, false),
            (Group::Iceboxed, true, false),
            (Group::PlanToApprove, false, true),
        ];

        for (group, logged_out, want) in table {
            assert_eq!(
                group.waits_on_user(logged_out),
                want,
                "{group:?} {logged_out}"
            );
        }
    }

    #[test]
    fn precedence_when_in_two_states() {
        assert_eq!(
            group_of(&facts("failure.changes", &[("checks", 1)])),
            Group::WaitingOnChecks
        );
        let both = [
            ("question", 9),
            ("comment-approval", 9),
            ("plan-approval", 9),
        ];

        assert_eq!(
            group_of(&facts("failure.ci", &both)),
            Group::CommentProposals
        );
        assert_eq!(
            group_of(&facts("failure.ci", &[("question", 1), ("request", 1)])),
            Group::WaitingForInput
        );
        assert_eq!(
            group_of(&GroupFacts {
                held: Held::Iceboxed,
                ..facts("pending.plan", &[("plan-approval", 1)])
            }),
            Group::Iceboxed
        );
        assert_eq!(
            group_of(&GroupFacts {
                removing: true,
                ..facts("pending.plan", &[("plan-approval", 1)])
            }),
            Group::Done
        );
        assert_eq!(
            group_of(&GroupFacts {
                cleanup_marked: true,
                ..facts("rest.idle", &[])
            }),
            Group::Done
        );
        assert_eq!(
            group_of(&GroupFacts {
                cleanup_marked: true,
                ..facts("failure.ci", &[])
            }),
            Group::CiFailing
        );
    }

    #[test]
    fn pending_checks_outrank_rest_but_not_a_working_agent_or_a_failure() {
        let table = [
            ("", Group::WaitingOnChecks),
            ("rest.idle", Group::WaitingOnChecks),
            ("wait.reviewer", Group::WaitingOnChecks),
            ("run.ci", Group::WaitingOnChecks),
            ("run.working", Group::BurningTokens),
            ("failure.unsaved", Group::Stuck),
        ];

        for (headline, want) in table {
            assert_eq!(
                group_of(&facts(headline, &[("checks", 1)])),
                want,
                "{headline}"
            );
        }
    }

    #[test]
    fn the_oldest_wait_ranks_first_and_no_start_ranks_last() {
        let old = rank_of(&facts("x", &[("question", 10), ("request", 4)]));
        let new = rank_of(&facts("x", &[("question", 20)]));
        let none = rank_of(&facts("run.working", &[]));

        assert!(old < new);
        assert_eq!(old.since, 4);
        let checked = rank_of(&facts("x", &[("checks", 0), ("question", 10)]));
        assert_eq!(checked.since, 10);
        assert_eq!(none.since, u64::MAX);
        assert!(new < none);
    }

    /// (name, headline, pending, since, iceboxed)
    type Row<'a> = (&'a str, &'a str, &'a [(&'a str, u64)], Option<u64>, bool);

    #[test]
    fn fifteen_mixed_workspaces_list_in_group_then_wait_then_name_order() {
        let rows: [Row<'_>; 15] = [
            ("idle-b", "rest.idle", &[], Some(5), false),
            ("work-b", "run.working", &[], Some(200), false),
            ("frozen", "rest.idle", &[], Some(1), true),
            ("ci-red", "failure.ci", &[], Some(50), false),
            (
                "plan-a",
                "pending.plan",
                &[("plan-approval", 300)],
                None,
                false,
            ),
            (
                "ask-new",
                "pending.question",
                &[("question", 900)],
                None,
                false,
            ),
            (
                "ask-old",
                "pending.question",
                &[("question", 100)],
                None,
                false,
            ),
            ("merged", "rest.merged", &[], Some(7), false),
            (
                "props-working",
                "run.working",
                &[("comment-approval", 800)],
                Some(1),
                false,
            ),
            ("work-a", "run.working", &[], Some(200), false),
            ("queued", "wait.ci", &[], Some(9), false),
            ("conflict", "failure.conflict", &[], Some(60), false),
            (
                "review",
                "pending.review",
                &[("review-to-read", 400)],
                None,
                false,
            ),
            ("idle-a", "rest.idle", &[], Some(5), false),
            ("nocard", "", &[], None, false),
        ];
        let ranked: Vec<(&str, Rank)> = rows
            .iter()
            .map(|(name, headline, pending, since, iceboxed)| {
                let facts = GroupFacts {
                    headline,
                    pending,
                    since: *since,
                    held: if *iceboxed { Held::Iceboxed } else { Held::No },
                    ..GroupFacts::default()
                };

                (*name, rank_of(&facts))
            })
            .collect();

        assert_eq!(
            order(&ranked, str::cmp),
            [
                "props-working",
                "ask-old",
                "ask-new",
                "plan-a",
                "review",
                "ci-red",
                "conflict",
                "work-a",
                "work-b",
                "queued",
                "idle-a",
                "idle-b",
                "nocard",
                "merged",
                "frozen",
            ]
        );
    }

    #[test]
    fn keys_round_trip_and_blocks_follow_the_order() {
        for group in Group::ALL {
            assert_eq!(Group::from_key(group.key()), Some(group));
        }

        assert!(
            Group::ALL
                .windows(2)
                .all(|pair| pair[0].block() <= pair[1].block())
        );
    }
}
