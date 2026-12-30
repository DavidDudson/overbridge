//! Whether and what to send an idle workspace whose PR has needs.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use ob_proto::state::NudgeRecord;
use ob_time::parse_utc;
use serde::{Deserialize, Serialize};

use crate::need::Need;

/// How often and how many times a need-set is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NudgeSettings {
    /// Minutes before the same need-set is sent again.
    pub cooldown_minutes: u64,
    /// Sends of one need-set before the PR is flagged instead.
    pub max_nudges: u64,
}

/// What to do about one unit's need-set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "act", rename_all = "lowercase")]
pub enum NudgeDecision {
    /// Send the nudge.
    Send,
    /// Wait.
    Hold {
        /// Why.
        why: &'static str,
    },
    /// Stop nagging and flag the PR in `@prs`.
    Flag,
}

/// Whether to send `hash` now, wait, or stop nagging and flag the PR.
#[must_use]
pub fn decide_nudge(
    rec: Option<&NudgeRecord>,
    hash: &str,
    now_ms: u64,
    settings: NudgeSettings,
) -> NudgeDecision {
    let Some(rec) = rec else {
        return NudgeDecision::Send;
    };
    let cooldown_ms = settings.cooldown_minutes.saturating_mul(60_000);
    let within = |at: &str| {
        parse_utc(at).is_some_and(|ms| now_ms.checked_sub(ms).is_none_or(|age| age < cooldown_ms))
    };
    if rec.failed_at.as_deref().is_some_and(within) {
        return NudgeDecision::Hold {
            why: "a delivery failed lately",
        };
    }
    if within(&rec.at) {
        return NudgeDecision::Hold {
            why: "nudged lately",
        };
    }
    if rec.hash == hash && rec.count >= settings.max_nudges {
        return NudgeDecision::Flag;
    }
    NudgeDecision::Send
}

/// The record after sending `hash` at `now_iso`: the count grows while the need-set stays the same.
#[must_use]
pub fn record_sent(rec: Option<&NudgeRecord>, hash: &str, now_iso: &str) -> NudgeRecord {
    NudgeRecord {
        hash: hash.to_owned(),
        at: now_iso.to_owned(),
        count: rec
            .filter(|rec| rec.hash == hash)
            .map_or(1, |rec| rec.count.saturating_add(1)),
        flagged: None,
        failed_at: None,
        prs: None,
        about: None,
        extra: ob_proto::Extra::new(),
    }
}

/// What a nudge is called in the inbox and why it was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgeLabel {
    pub summary: String,
    pub why: String,
}

/// What the needs of a unit are about, each said once, bottom layer first.
#[must_use]
pub fn nudge_about(layers: &[NudgeLayer]) -> String {
    let mut seen = BTreeSet::new();

    layers
        .iter()
        .flat_map(|layer| &layer.needs)
        .map(Need::about)
        .filter(|about| seen.insert(about.clone()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The label of the `number`th of `most` nudges.
#[must_use]
pub fn nudge_label(layers: &[NudgeLayer], number: u64, most: u64) -> NudgeLabel {
    let needed: Vec<String> = layers
        .iter()
        .filter(|layer| !layer.needs.is_empty())
        .map(|layer| {
            let needs: Vec<&str> = layer.needs.iter().map(|need| need.text.as_str()).collect();

            format!("#{} still needed {}", layer.pr, needs.join("; "))
        })
        .collect();

    NudgeLabel {
        summary: format!("Nudge {number} of {most}: {}", nudge_about(layers)),
        why: format!("It was at rest, and {}", needed.join(". ")),
    }
}

/// One layer of a unit as the message lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NudgeLayer {
    /// PR number.
    pub pr: u64,
    /// Web address.
    pub url: String,
    /// What it lacks.
    pub needs: Vec<Need>,
}

/// Who fixes a main-wide break: the one workspace routed to it, or the others told to leave it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum MainRole {
    /// This workspace opens the fixing PR.
    Fixer {
        /// The red checks.
        checks: Vec<String>,
        /// The default branch.
        branch: String,
    },
    /// Another workspace fixes it.
    Other {
        /// The workspace routed to the fix.
        fixer: String,
        /// The red checks.
        checks: Vec<String>,
        /// The default branch.
        branch: String,
    },
}

fn main_note(role: &MainRole) -> String {
    let (checks, branch) = match role {
        MainRole::Fixer { checks, branch } | MainRole::Other { checks, branch, .. } => {
            (checks, branch)
        }
    };
    let names = checks.join(", ");
    let are = if checks.len() == 1 { "is" } else { "are" };
    match role {
        MainRole::Fixer { .. } => format!(
            " {names} {are} red on {branch} itself. Only you are routed to fix it. Open a PR against {branch} for that and say so in your report."
        ),
        MainRole::Other { fixer, .. } => format!(
            " {names} {are} red on {branch} itself. {fixer} is routed to fix it, so do not fix it here. Fix only what is yours. Merge {branch} once it is green."
        ),
    }
}

/// The message sent to a workspace, one line. Layers are listed bottom to top.
pub fn nudge_message(layers: &[NudgeLayer], main: Option<&MainRole>) -> String {
    let needy: Vec<&NudgeLayer> = layers
        .iter()
        .filter(|layer| !layer.needs.is_empty())
        .collect();
    let stack = layers.len() > 1;
    let lead = if stack {
        format!(
            "Your stack has {} PRs, work bottom to top, and {} of them need you",
            layers.len(),
            needy.len()
        )
    } else {
        format!(
            "{} needs you",
            needy
                .first()
                .map_or("undefined", |layer| layer.url.as_str())
        )
    };
    let list: Vec<String> = needy
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let parts = layer
                .needs
                .iter()
                .enumerate()
                .map(|(position, need)| format!("({}) {}", position.saturating_add(1), need.text))
                .collect::<Vec<_>>()
                .join("; ");
            if stack {
                format!("[{}] {}: {parts}", index.saturating_add(1), layer.url)
            } else {
                parts
            }
        })
        .collect();
    let note = main.map_or_default(main_note);

    [
        format!("overbridge watch nudge: {lead}. {}", list.join(" ")),
        note.trim().to_owned(),
        "First check if each CI failure is also red on the default branch. If it is (a main-wide break), say so and fix only what is yours. Do not all pile on.".to_owned(),
        "Then run /merge-main only if a PR conflicts, needs a change from the default branch or must be up to date to merge. Resolve the bot review comments. Run checks with `overbridge check`, push and report what is left.".to_owned(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// One workspace's open PRs that a main-wide break touches.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MainCandidate {
    /// The workspace.
    pub ws: String,
    /// Lowest PR number in the unit: the tie-break, so the choice is stable.
    pub pr: u64,
}

/// The workspace routed to fix a break on one repo: the one already routed when it still has the failure, else the lowest PR.
pub fn route_main_fix(candidates: &[MainCandidate], previous: Option<&str>) -> Option<String> {
    previous
        .filter(|ws_name| candidates.iter().any(|cand| cand.ws == *ws_name))
        .map(str::to_owned)
        .or_else(|| {
            candidates
                .iter()
                .min_by(|left, right| left.pr.cmp(&right.pr).then_with(|| left.ws.cmp(&right.ws)))
                .map(|cand| cand.ws.clone())
        })
}

/// A workspace holding a PR, for the choice of which one keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Holder {
    /// The workspace.
    pub ws: String,
    /// The PR numbers it holds.
    pub prs: BTreeSet<u64>,
    /// Whether its agent is idle.
    pub idle: bool,
    /// The watch's own workspace for this PR.
    pub watched: bool,
}

/// Which of two workspaces holding the same PR keeps it: the one the watch holds, then the one covering more PRs
/// (a stack over a single layer), then an active agent over an idle one, then the name.
#[must_use]
pub fn holder_order(left: &Holder, right: &Holder) -> Ordering {
    right
        .watched
        .cmp(&left.watched)
        .then_with(|| right.prs.len().cmp(&left.prs.len()))
        .then_with(|| left.idle.cmp(&right.idle))
        .then_with(|| left.ws.cmp(&right.ws))
}

/// The workspaces among `holders` (all one repo) that duplicate another: every PR they hold another keeps. Each maps to the one it duplicates.
#[must_use]
pub fn duplicates_of(holders: &[Holder]) -> BTreeMap<String, String> {
    let mut sorted: Vec<&Holder> = holders.iter().collect();
    sorted.sort_by(|left, right| holder_order(left, right));
    sorted
        .iter()
        .enumerate()
        .filter_map(|(index, holder)| {
            sorted
                .iter()
                .take(index)
                .find(|other| other.ws != holder.ws && holder.prs.is_subset(&other.prs))
                .map(|other| (holder.ws.clone(), other.ws.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need::NeedKind;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const NOW: u64 = 1_797_330_615_000; // 2026-12-15T10:30:15Z

    #[test]
    fn a_nudge_is_labelled_by_its_number_and_what_it_is_about() {
        let red = |pr: u64| NudgeLayer {
            pr,
            url: String::new(),
            needs: vec![Need {
                kind: NeedKind::Ci,
                key: "ci:auth-tests,lint".into(),
                text: "failing checks: auth-tests, lint".into(),
            }],
        };

        assert_eq!(
            nudge_label(&[red(7), red(8)], 2, 3),
            NudgeLabel {
                summary: "Nudge 2 of 3: auth-tests, lint".into(),
                why: "It was at rest, and #7 still needed failing checks: auth-tests, lint. #8 still needed failing checks: auth-tests, lint".into(),
            }
        );
    }
    const SETTINGS: NudgeSettings = NudgeSettings {
        cooldown_minutes: 30,
        max_nudges: 3,
    };

    fn rec(hash: &str, at: &str, count: u64, failed: Option<&str>) -> NudgeRecord {
        NudgeRecord {
            hash: hash.into(),
            at: at.into(),
            count,
            flagged: None,
            failed_at: failed.map(str::to_owned),
            prs: None,
            about: None,
            extra: ob_proto::Extra::new(),
        }
    }

    #[rstest]
    #[case::never_sent(None, NudgeDecision::Send)]
    #[case::sent_lately(
        Some(rec("h", "2026-12-15T10:10:15Z", 1, None)),
        NudgeDecision::Hold { why: "nudged lately" }
    )]
    #[case::failed_lately(
        Some(rec("h", "2026-12-15T08:00:00Z", 1, Some("2026-12-15T10:20:00Z"))),
        NudgeDecision::Hold { why: "a delivery failed lately" }
    )]
    #[case::failure_long_ago(
        Some(rec("h", "2026-12-15T08:00:00Z", 1, Some("2026-12-15T09:00:00Z"))),
        NudgeDecision::Send
    )]
    #[case::same_needs_after_cooldown(
        Some(rec("h", "2026-12-15T09:00:00Z", 1, None)),
        NudgeDecision::Send
    )]
    #[case::same_needs_at_the_max(
        Some(rec("h", "2026-12-15T09:00:00Z", 3, None)),
        NudgeDecision::Flag
    )]
    #[case::other_needs_at_the_max(
        Some(rec("old", "2026-12-15T09:00:00Z", 3, None)),
        NudgeDecision::Send
    )]
    fn decides(#[case] record: Option<NudgeRecord>, #[case] want: NudgeDecision) {
        assert_eq!(decide_nudge(record.as_ref(), "h", NOW, SETTINGS), want);
    }

    #[test]
    fn count_grows_only_while_the_need_set_is_the_same() {
        let old = rec("h", "2026-12-15T09:00:00Z", 2, None);
        assert_eq!(record_sent(Some(&old), "h", "t").count, 3);
        assert_eq!(record_sent(Some(&old), "other", "t").count, 1);
        assert_eq!(record_sent(None, "h", "t").count, 1);
    }

    fn layer(pr: u64, texts: &[&str]) -> NudgeLayer {
        NudgeLayer {
            pr,
            url: format!("https://github.com/o/r/pull/{pr}"),
            needs: texts
                .iter()
                .map(|text| Need {
                    kind: NeedKind::Ci,
                    key: (*text).into(),
                    text: (*text).into(),
                })
                .collect(),
        }
    }

    const TAIL: &str = "First check if each CI failure is also red on the default branch. If it is (a main-wide break), say so and fix only what is yours. Do not all pile on. Then run /merge-main only if a PR conflicts, needs a change from the default branch or must be up to date to merge. Resolve the bot review comments. Run checks with `overbridge check`, push and report what is left.";

    #[test]
    fn one_pr_message() {
        assert_eq!(
            nudge_message(&[layer(7, &["a", "b"])], None),
            format!(
                "overbridge watch nudge: https://github.com/o/r/pull/7 needs you. (1) a; (2) b {TAIL}"
            )
        );
    }

    #[test]
    fn stack_message_lists_needy_layers_and_the_main_note() {
        let layers = [layer(1, &[]), layer(2, &["x"]), layer(3, &["y"])];
        let main = MainRole::Other {
            fixer: "ws-9".into(),
            checks: vec!["test".into()],
            branch: "main".into(),
        };
        assert_eq!(
            nudge_message(&layers, Some(&main)),
            format!(
                "overbridge watch nudge: Your stack has 3 PRs, work bottom to top, and 2 of them need you. [1] https://github.com/o/r/pull/2: (1) x [2] https://github.com/o/r/pull/3: (1) y test is red on main itself. ws-9 is routed to fix it, so do not fix it here. Fix only what is yours. Merge main once it is green. {TAIL}"
            )
        );
    }

    #[test]
    fn the_fixer_is_told_to_open_the_pr() {
        let main = MainRole::Fixer {
            checks: vec!["a".into(), "b".into()],
            branch: "main".into(),
        };
        assert!(nudge_message(&[layer(7, &["x"])], Some(&main)).contains(
            "a, b are red on main itself. Only you are routed to fix it. Open a PR against main for that and say so in your report."
        ));
    }

    fn cand(ws: &str, pr: u64) -> MainCandidate {
        MainCandidate { ws: ws.into(), pr }
    }

    #[test]
    fn routing_keeps_the_previous_fixer_else_the_lowest_pr() {
        let cand = [cand("b", 5), cand("a", 5), cand("c", 9)];
        assert_eq!(route_main_fix(&cand, Some("c")).as_deref(), Some("c"));
        assert_eq!(route_main_fix(&cand, Some("gone")).as_deref(), Some("a"));
        assert_eq!(route_main_fix(&cand, None).as_deref(), Some("a"));
        assert_eq!(route_main_fix(&[], None), None);
    }

    /// A holder whose agent is busy and whose PRs are not watched.
    fn holder(ws: &str, prs: &[u64]) -> Holder {
        Holder {
            ws: ws.into(),
            prs: prs.iter().copied().collect(),
            idle: false,
            watched: false,
        }
    }

    /// A holder whose agent is idle.
    fn idle_holder(ws: &str, prs: &[u64]) -> Holder {
        Holder {
            idle: true,
            ..holder(ws, prs)
        }
    }

    /// A holder whose agent is idle and whose PRs are watched.
    fn watched_holder(ws: &str, prs: &[u64]) -> Holder {
        Holder {
            watched: true,
            ..idle_holder(ws, prs)
        }
    }

    #[test]
    fn a_stack_keeps_the_prs_a_single_layer_also_holds() {
        let holders = [
            holder("single", &[2]),
            idle_holder("stack", &[1, 2, 3]),
            idle_holder("other", &[9]),
        ];
        assert_eq!(
            duplicates_of(&holders),
            BTreeMap::from([("single".to_owned(), "stack".to_owned())])
        );
    }

    #[test]
    fn the_watched_workspace_beats_an_active_one() {
        let holders = [holder("active", &[4]), watched_holder("watched", &[4])];
        assert_eq!(
            duplicates_of(&holders),
            BTreeMap::from([("active".to_owned(), "watched".to_owned())])
        );
    }
}
