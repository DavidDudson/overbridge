//! What brings a watched workspace back and what it is told.

use ob_proto::state::{WatchEntry, WatchFired};
use regress::Regex;
use serde::{Deserialize, Serialize};

use crate::facts::{Activity, PrFacts};
use crate::hold::{DraftHold, fails_only_with_main};

/// Marks a prompt as the watch's, so a turn it started is known as such.
pub const WATCH_MARKER: &str = "overbridge watch:";

/// Ends every watch task: the watch brings the workspace back if CI fails again, so nobody waits on it.
pub const PUSH_AND_STOP: &str = "Then push and stop.";

/// What brings a watched workspace back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TriggerKind {
    /// The PR is stacked on a branch that already merged.
    Retarget,
    /// Bot review activity or open bot threads.
    Feedback,
    /// A merge conflict.
    Conflict,
    /// Failed CI.
    Ci,
}

/// Most conflicting files a task names.
const MAX_NAMED_FILES: usize = 10;

/// One reason to wake a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    /// What it is.
    pub kind: TriggerKind,
    /// For feedback: how many bot review threads were open when it fired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u64>,
    /// What it fired for: the newest bot activity time for feedback, the PR head for the others.
    pub key: String,
    /// For people: `CodeRabbit commented`, `CI failed`.
    pub why: String,
}

/// What holds a PR's conflict and CI triggers back on one tick.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerGate {
    /// Whether the PR is a held draft.
    pub draft: DraftHold,
    /// Checks red on the default branch.
    pub main_failing: Vec<String>,
}

/// Nothing holds a trigger back.
pub const OPEN_GATE: TriggerGate = TriggerGate {
    draft: DraftHold::Open,
    main_failing: Vec::new(),
};

/// The newest review or comment by a login that matches `bots` after `since` (ISO), with its login.
#[must_use]
pub fn new_bot_activity(
    activity: &Activity,
    bots: &[Regex],
    since: &str,
) -> Option<(String, String)> {
    activity
        .iter()
        .filter(|(login, at)| *at > since && bots.iter().any(|bot| bot.find(login).is_some()))
        .fold(None::<(&str, &str)>, |best, (login, at)| match best {
            Some((_, best_at)) if at <= best_at => best,
            _ => Some((login, at)),
        })
        .map(|(login, at)| (login.to_owned(), at.to_owned()))
}

/// `merge conflict`, with the conflicting files and the ones the last task did not name. File names are a PR's own text, so
/// they stay on one line.
fn conflict_why(files: &[String], added: &[&str]) -> String {
    let listed = |names: Vec<&str>| {
        let more = names.len().saturating_sub(MAX_NAMED_FILES);
        let shown: Vec<String> = names
            .into_iter()
            .take(MAX_NAMED_FILES)
            .map(|name| name.replace(char::is_control, " "))
            .collect();
        let rest = if more == 0 {
            String::new()
        } else {
            format!(" and {more} more")
        };

        format!("{}{rest}", shown.join(", "))
    };

    if files.is_empty() {
        return "merge conflict".to_owned();
    }
    let all = listed(files.iter().map(String::as_str).collect());
    if added.is_empty() {
        format!("merge conflict in {all}")
    } else {
        format!("merge conflict in {all} (new: {})", listed(added.to_vec()))
    }
}

fn threads_text(num: u64) -> String {
    format!(
        "{num} unresolved bot review thread{}",
        if num == 1 { "" } else { "s" }
    )
}

/// The triggers `row` fires for `entry`.
///
/// Each fires once per bot activity, per head commit, or per count of open bot threads.
/// Feedback and conflicts read the PR as it is now (open bot threads, `mergeable`), so what was there before the watch
/// began fires too; only bot activity needs a time to compare with. `gate` holds conflicts and CI back.
#[must_use]
pub fn triggers_for(
    entry: &WatchEntry,
    row: &PrFacts,
    bots: &[Regex],
    gate: &TriggerGate,
) -> Vec<Trigger> {
    let head = row.head.as_deref().unwrap_or("");
    let unheld = gate.draft == DraftHold::Open;
    let activity = new_bot_activity(&row.activity, bots, &entry.noticed_at);
    let threads = row.bot_threads.unwrap_or(0);
    let fired = entry.fired.as_ref();
    let new_threads = threads > 0
        && fired.and_then(|fired| fired.threads.as_deref()) != Some(threads.to_string().as_str());
    let why = [
        activity
            .as_ref()
            .map(|(login, _)| format!("{login} reviewed or commented")),
        new_threads.then(|| threads_text(threads)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let failing = row.failing.as_deref().unwrap_or(&[]);

    let feedback = (activity.is_some() || new_threads).then(|| Trigger {
        kind: TriggerKind::Feedback,
        threads: (threads > 0).then_some(threads),
        key: activity.map_or_default(|(_, at)| at),
        why,
    });
    let files = row.conflict_files.as_deref().unwrap_or_default();
    // the base moved and more files conflict now than the last task named
    let added: Vec<&str> = fired
        .and_then(|fired| fired.conflict_files.as_ref())
        .map_or_else(Vec::new, |named| {
            files
                .iter()
                .filter(|file| !named.contains(file))
                .map(String::as_str)
                .collect()
        });
    let conflict = (unheld
        && row.mergeable.as_deref() == Some("CONFLICTING")
        && (fired.and_then(|fired| fired.conflict.as_deref()) != Some(head) || !added.is_empty()))
    .then(|| Trigger {
        kind: TriggerKind::Conflict,
        threads: None,
        key: head.to_owned(),
        why: conflict_why(files, &added),
    });
    let ci = (unheld
        && row.ci.as_deref() == Some("failure")
        && !fails_only_with_main(failing, row.checks_cut, &gate.main_failing)
        && fired.and_then(|fired| fired.ci.as_deref()) != Some(head))
    .then(|| Trigger {
        kind: TriggerKind::Ci,
        threads: None,
        key: head.to_owned(),
        why: "CI failed".into(),
    });

    // a draft is retargeted too: its changes are stranded either way
    let retarget = row
        .parent_merged
        .filter(|_| fired.and_then(|fired| fired.retarget.as_deref()) != Some(head))
        .map(|parent| Trigger {
            kind: TriggerKind::Retarget,
            threads: None,
            key: head.to_owned(),
            why: format!("its parent #{parent} already merged"),
        });

    [retarget, feedback, conflict, ci]
        .into_iter()
        .flatten()
        .collect()
}

/// `fired` minus what the PR no longer shows, so the same state coming back fires again; `None` when nothing changes.
#[must_use]
pub fn rearm_fired(
    fired: Option<&WatchFired>,
    ci: Option<&str>,
    bot_threads: Option<u64>,
    mergeable: Option<&str>,
) -> Option<WatchFired> {
    let fired = fired?;
    let drop_threads = fired.threads.is_some() && bot_threads.unwrap_or(0) == 0;
    // `none` can be a list read that missed the rollup, so only a running or passing CI proves the failure went away
    let drop_ci = fired.ci.is_some()
        && fired.ci_rearmed != fired.ci
        && matches!(ci, Some("pending" | "success"));
    // an unknown merge state may still be a conflict
    let drop_conflict = fired.conflict.is_some() && mergeable == Some("MERGEABLE");
    if !drop_threads && !drop_ci && !drop_conflict {
        return None;
    }
    let mut next = fired.clone();
    if drop_threads {
        next.threads = None;
    }
    if drop_conflict {
        next.conflict = None;
        next.conflict_files = None;
    }
    if drop_ci {
        next.ci_rearmed = next.ci.take();
    }
    Some(next)
}

/// `entry` once `triggers` went out for `row`: a conflict task also records the files it named.
#[must_use]
pub fn mark_sent(entry: &WatchEntry, triggers: &[Trigger], now: &str, row: &PrFacts) -> WatchEntry {
    let sent = mark_fired(entry, triggers, now);
    if !triggers.iter().any(|one| one.kind == TriggerKind::Conflict) {
        return sent;
    }

    WatchEntry {
        fired: sent.fired.map(|fired| WatchFired {
            conflict_files: row.conflict_files.clone(),
            ..fired
        }),
        ..sent
    }
}

/// `entry` once `triggers` were delivered at `now_iso`: feedback moves the notice on, the others remember the head they fired for.
#[must_use]
pub fn mark_fired(entry: &WatchEntry, triggers: &[Trigger], now_iso: &str) -> WatchEntry {
    let has = |kind| triggers.iter().find(|trigger| trigger.kind == kind);
    let feedback = has(TriggerKind::Feedback);
    let mut fired = entry.fired.clone().unwrap_or_else(|| WatchFired {
        ci: None,
        conflict: None,
        conflict_files: None,
        threads: None,
        ci_rearmed: None,
        retarget: None,
        extra: ob_proto::Extra::new(),
    });
    if let Some(trigger) = has(TriggerKind::Retarget) {
        fired.retarget = Some(trigger.key.clone());
    }
    if let Some(trigger) = has(TriggerKind::Conflict) {
        fired.conflict = Some(trigger.key.clone());
    }
    if let Some(trigger) = feedback {
        fired.threads = trigger.threads.map(|num| num.to_string());
    }
    if let Some(trigger) = has(TriggerKind::Ci) {
        fired.ci = Some(trigger.key.clone());
    }
    WatchEntry {
        failure: None,
        failed_at: None,
        noticed_at: if feedback.is_some() {
            now_iso.to_owned()
        } else {
            entry.noticed_at.clone()
        },
        feedback_fired: Some(feedback.is_some()),
        fired: Some(fired),
        fired_at: Some(now_iso.to_owned()),
        fired_for: Some(
            triggers
                .iter()
                .map(|trigger| trigger.why.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        ..entry.clone()
    }
}

/// The triggers a wake from `@prs` sends: a conflict and failed CI when the PR has them, else a pass over the review feedback.
/// The head-keyed kinds need the head, so the tick knows they fired.
#[must_use]
pub fn manual_triggers(row: &PrFacts) -> Vec<Trigger> {
    let head = row.head.as_deref().filter(|head| !head.is_empty());
    let found: Vec<Trigger> = [
        head.filter(|_| row.parent_merged.is_some())
            .zip(row.parent_merged)
            .map(|(head, parent)| Trigger {
                kind: TriggerKind::Retarget,
                threads: None,
                key: head.to_owned(),
                why: format!("its parent #{parent} already merged"),
            }),
        head.filter(|_| row.mergeable.as_deref() == Some("CONFLICTING"))
            .map(|head| Trigger {
                kind: TriggerKind::Conflict,
                threads: None,
                key: head.to_owned(),
                why: "merge conflict".into(),
            }),
        head.filter(|_| row.ci.as_deref() == Some("failure"))
            .map(|head| Trigger {
                kind: TriggerKind::Ci,
                threads: None,
                key: head.to_owned(),
                why: "CI failed".into(),
            }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !found.is_empty() {
        return found;
    }
    // carry the open count, so the next tick does not send the same threads again
    vec![Trigger {
        kind: TriggerKind::Feedback,
        threads: row.bot_threads.filter(|num| *num > 0),
        key: String::new(),
        why: "woken from @prs".into(),
    }]
}

/// A stack layer the task is about, when the workspace's HEAD sits on another layer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskLayer {
    /// The registered repo.
    pub repo: String,
    /// The layer's branch.
    pub branch: String,
}

/// What the triggers ask about, for the digest of the held context bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent flag per trigger kind"
)]
pub struct Wants {
    /// Review feedback.
    pub feedback: bool,
    /// A conflict.
    pub conflict: bool,
    /// Failed CI.
    pub ci: bool,
    /// A base that already merged.
    pub retarget: bool,
}

/// What `triggers` ask about.
#[must_use]
pub fn wants_of(triggers: &[Trigger]) -> Wants {
    let any = |kind| triggers.iter().any(|trigger| trigger.kind == kind);
    Wants {
        feedback: any(TriggerKind::Feedback),
        conflict: any(TriggerKind::Conflict),
        ci: any(TriggerKind::Ci),
        retarget: any(TriggerKind::Retarget),
    }
}

/// The task the agent gets.
///
/// Review feedback goes to `/pickup`, which also syncs a conflicting branch and gets CI green; a conflict alone to
/// `/merge-main`; failed CI alone to a plain request. Each says why, names the stack layer to move to when `layer` is
/// given, and ends at the push. A `digest` follows the task.
#[must_use]
pub fn prompt_for(
    triggers: &[Trigger],
    url: &str,
    digest: Option<&str>,
    layer: Option<&TaskLayer>,
) -> String {
    let why = format!(
        "{WATCH_MARKER} {} on {url}",
        triggers
            .iter()
            .map(|trigger| trigger.why.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let wants = wants_of(triggers);
    let facts = digest
        .filter(|detail| !detail.is_empty())
        .map_or_default(|detail| format!(" {detail}"));
    let mv = layer
        .map_or_default(|layer| {
            format!(
                " `{}` is a layer of your stack. Move to it with `gh stack up` or `gh stack down`. Record it with the `pr_record` tool for {}. Then start.",
                layer.branch, layer.repo
            )
        });

    let retarget = if wants.retarget {
        format!(
            " First retarget it with `overbridge gh pr edit {url} --base <default branch>`, so its changes are not stranded."
        )
    } else {
        String::new()
    };

    let ci = if wants.ci && wants.retarget {
        " Also read the failing checks once with the `pr_checks` tool and fix them."
    } else {
        ""
    };

    if wants.feedback {
        format!("/pickup {url} ({why}).{mv}{retarget}{ci}{facts} {PUSH_AND_STOP}")
    } else if wants.conflict || wants.retarget {
        format!("/merge-main ({why}).{mv}{retarget}{ci}{facts} {PUSH_AND_STOP}")
    } else {
        format!(
            "{why}.{mv} Read the failing checks once with the `pr_checks` tool and fix them.{facts} {PUSH_AND_STOP}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const URL: &str = "https://github.com/o/r/pull/7";

    fn bots() -> Vec<Regex> {
        vec![Regex::with_flags("coderabbit", "i").unwrap_or_else(|err| panic!("{err}"))]
    }

    fn entry(noticed: &str, fired: Option<WatchFired>) -> WatchEntry {
        WatchEntry {
            repo: "r".into(),
            slug: "o/r".into(),
            branch: "b".into(),
            pr: 7,
            ws: "w".into(),
            title: None,
            agent: None,
            launch: None,
            since: "2026-12-01T00:00:00.000Z".into(),
            noticed_at: noticed.into(),
            fired,
            fired_at: None,
            fired_for: None,
            feedback_fired: None,
            turn_started_at: None,
            seen: None,
            failure: Some("old".into()),
            failed_at: Some("2026-12-01T00:00:00.000Z".into()),
            listed: None,
            paused: None,
            extra: ob_proto::Extra::new(),
        }
    }

    fn fired(ci: Option<&str>, conflict: Option<&str>, threads: Option<&str>) -> WatchFired {
        WatchFired {
            ci: ci.map(str::to_owned),
            conflict: conflict.map(str::to_owned),
            conflict_files: None,
            threads: threads.map(str::to_owned),
            ci_rearmed: None,
            retarget: None,
            extra: ob_proto::Extra::new(),
        }
    }

    fn row() -> PrFacts {
        PrFacts {
            url: URL.into(),
            head: Some("abc".into()),
            ..PrFacts::default()
        }
    }

    #[rstest]
    #[case::same_files(&["a.rs"], None)]
    #[case::fewer_files(&[], None)]
    #[case::a_new_file(&["a.rs", "b.rs"], Some("merge conflict in a.rs, b.rs (new: b.rs)"))]
    fn a_conflict_fires_again_only_for_a_file_it_did_not_name(
        #[case] now: &[&str],
        #[case] why: Option<&str>,
    ) {
        let named = WatchFired {
            conflict_files: Some(vec!["a.rs".to_owned()]),
            ..fired(None, Some("h1"), None)
        };
        let entry = WatchEntry {
            fired: Some(named),
            ..entry("2026-12-10T00:00:00Z", None)
        };
        let row = PrFacts {
            head: Some("h1".into()),
            mergeable: Some("CONFLICTING".into()),
            conflict_files: Some(now.iter().map(|&name| name.to_owned()).collect()),
            ..PrFacts::default()
        };

        let got = triggers_for(&entry, &row, &[], &OPEN_GATE);

        assert_eq!(got.first().map(|trigger| trigger.why.as_str()), why);
    }

    #[test]
    fn a_merged_parent_asks_for_a_retarget_once_per_head() {
        let stranded = PrFacts {
            parent_merged: Some(3100),
            draft: true,
            ..row()
        };
        let watched = entry("2026-12-10T00:00:00Z", None);

        let first = triggers_for(&watched, &stranded, &bots(), &OPEN_GATE);
        assert_eq!(kinds(&first), [(TriggerKind::Retarget, "abc")]);
        assert_eq!(
            prompt_for(&first, URL, None, None),
            "/merge-main (overbridge watch: its parent #3100 already merged on https://github.com/o/r/pull/7). First retarget it with `overbridge gh pr edit https://github.com/o/r/pull/7 --base <default branch>`, so its changes are not stranded. Then push and stop."
        );

        let after = mark_fired(&watched, &first, "2026-12-15T00:00:00.000Z");
        assert_eq!(
            kinds(&triggers_for(&after, &stranded, &bots(), &OPEN_GATE)),
            []
        );
    }

    fn kinds(triggers: &[Trigger]) -> Vec<(TriggerKind, &str)> {
        triggers
            .iter()
            .map(|trigger| (trigger.kind, trigger.key.as_str()))
            .collect()
    }

    #[test]
    fn a_quiet_pr_fires_nothing() {
        assert_eq!(
            triggers_for(
                &entry("2026-12-10T00:00:00Z", None),
                &row(),
                &bots(),
                &OPEN_GATE
            ),
            []
        );
    }

    #[test]
    fn newest_bot_activity_after_the_notice_fires_feedback() {
        let mut row = row();
        row.activity = Activity::from_iter([
            ("CodeRabbitAI".to_owned(), "2026-12-11T00:00:00Z".to_owned()),
            ("human".to_owned(), "2026-12-12T00:00:00Z".to_owned()),
            (
                "coderabbit-old".to_owned(),
                "2026-12-09T00:00:00Z".to_owned(),
            ),
        ]);
        let got = triggers_for(
            &entry("2026-12-10T00:00:00Z", None),
            &row,
            &bots(),
            &OPEN_GATE,
        );
        assert_eq!(
            got,
            [Trigger {
                kind: TriggerKind::Feedback,
                threads: None,
                key: "2026-12-11T00:00:00Z".into(),
                why: "CodeRabbitAI reviewed or commented".into(),
            }]
        );
    }

    #[test]
    fn open_threads_fire_once_per_count() {
        let mut row = row();
        row.bot_threads = Some(2);
        let watched = entry("2026-12-10T00:00:00Z", None);
        let got = triggers_for(&watched, &row, &bots(), &OPEN_GATE);
        assert_eq!(
            got.first()
                .map(|trigger| (trigger.threads, trigger.why.as_str())),
            Some((Some(2), "2 unresolved bot review threads"))
        );
        let same = entry("2026-12-10T00:00:00Z", Some(fired(None, None, Some("2"))));
        assert_eq!(triggers_for(&same, &row, &bots(), &OPEN_GATE), []);
    }

    #[test]
    fn conflict_and_ci_fire_once_per_head() {
        let mut row = row();
        row.mergeable = Some("CONFLICTING".into());
        row.ci = Some("failure".into());
        let fresh = entry("2026-12-10T00:00:00Z", None);
        assert_eq!(
            kinds(&triggers_for(&fresh, &row, &bots(), &OPEN_GATE)),
            [(TriggerKind::Conflict, "abc"), (TriggerKind::Ci, "abc")]
        );
        let done = entry(
            "2026-12-10T00:00:00Z",
            Some(fired(Some("abc"), Some("abc"), None)),
        );
        assert_eq!(triggers_for(&done, &row, &bots(), &OPEN_GATE), []);
        let moved = entry(
            "2026-12-10T00:00:00Z",
            Some(fired(Some("old"), Some("old"), None)),
        );
        assert_eq!(triggers_for(&moved, &row, &bots(), &OPEN_GATE).len(), 2);
    }

    #[test]
    fn the_gate_holds_back_drafts_and_main_wide_failures() {
        let mut row = row();
        row.mergeable = Some("CONFLICTING".into());
        row.ci = Some("failure".into());
        row.failing = Some(vec!["test".into()]);
        row.bot_threads = Some(1);
        let entry = entry("2026-12-10T00:00:00Z", None);
        let held = TriggerGate {
            draft: DraftHold::Held,
            main_failing: vec![],
        };
        assert_eq!(
            kinds(&triggers_for(&entry, &row, &bots(), &held)),
            [(TriggerKind::Feedback, "")]
        );
        let main = TriggerGate {
            draft: DraftHold::Open,
            main_failing: vec!["test".into()],
        };
        assert_eq!(
            kinds(&triggers_for(&entry, &row, &bots(), &main)),
            [(TriggerKind::Feedback, ""), (TriggerKind::Conflict, "abc")]
        );
    }

    #[test]
    fn rearming_forgets_what_the_pr_no_longer_shows() {
        let fired = fired(Some("abc"), Some("abc"), Some("2"));
        assert_eq!(
            rearm_fired(Some(&fired), Some("failure"), Some(2), None),
            None
        );
        assert_eq!(rearm_fired(Some(&fired), Some("none"), Some(2), None), None);
        let after = rearm_fired(Some(&fired), Some("success"), Some(0), None);
        assert_eq!(
            after,
            Some(WatchFired {
                ci: None,
                conflict: Some("abc".into()),
                conflict_files: None,
                retarget: None,
                threads: None,
                ci_rearmed: Some("abc".into()),
                extra: ob_proto::Extra::new(),
            })
        );
        // a failure already re-armed for this head is not re-armed twice
        let again = WatchFired {
            ci_rearmed: Some("abc".into()),
            ..fired
        };
        assert_eq!(
            rearm_fired(Some(&again), Some("pending"), Some(2), None),
            None
        );
        assert_eq!(rearm_fired(None, Some("success"), None, None), None);
    }

    #[test]
    fn marking_fired_moves_the_notice_only_for_feedback() {
        let entry = entry("2026-12-10T00:00:00Z", None);
        let ci = Trigger {
            kind: TriggerKind::Ci,
            threads: None,
            key: "abc".into(),
            why: "CI failed".into(),
        };
        let after_ci = mark_fired(&entry, std::slice::from_ref(&ci), "2026-12-15T00:00:00Z");
        assert_eq!(after_ci.noticed_at, "2026-12-10T00:00:00Z");
        assert_eq!(after_ci.feedback_fired, Some(false));
        assert_eq!(
            after_ci
                .fired
                .as_ref()
                .and_then(|fired| fired.ci.as_deref()),
            Some("abc")
        );
        assert_eq!((after_ci.failure, after_ci.failed_at), (None, None));
        assert_eq!(after_ci.fired_for.as_deref(), Some("CI failed"));

        let feedback = Trigger {
            kind: TriggerKind::Feedback,
            threads: Some(3),
            key: "x".into(),
            why: "3 unresolved bot review threads".into(),
        };
        let after = mark_fired(&entry, &[feedback, ci], "2026-12-15T00:00:00Z");
        assert_eq!(after.noticed_at, "2026-12-15T00:00:00Z");
        assert_eq!(after.feedback_fired, Some(true));
        assert_eq!(
            after.fired_for.as_deref(),
            Some("3 unresolved bot review threads, CI failed")
        );
        assert_eq!(
            after
                .fired
                .as_ref()
                .and_then(|fired| fired.threads.as_deref()),
            Some("3")
        );
    }

    #[test]
    fn a_manual_wake_sends_conflict_and_ci_else_feedback() {
        let mut row = row();
        row.bot_threads = Some(2);
        assert_eq!(
            manual_triggers(&row),
            [Trigger {
                kind: TriggerKind::Feedback,
                threads: Some(2),
                key: String::new(),
                why: "woken from @prs".into(),
            }]
        );
        row.mergeable = Some("CONFLICTING".into());
        row.ci = Some("failure".into());
        assert_eq!(
            kinds(&manual_triggers(&row)),
            [(TriggerKind::Conflict, "abc"), (TriggerKind::Ci, "abc")]
        );
        row.head = None;
        assert_eq!(kinds(&manual_triggers(&row)), [(TriggerKind::Feedback, "")]);
    }

    fn trigger(kind: TriggerKind, why: &str) -> Trigger {
        Trigger {
            kind,
            threads: None,
            key: String::new(),
            why: why.into(),
        }
    }

    #[test]
    fn prompts_by_kind() {
        let layer = TaskLayer {
            repo: "r".into(),
            branch: "feat-2".into(),
        };
        assert_eq!(
            prompt_for(
                &[
                    trigger(TriggerKind::Feedback, "bot commented"),
                    trigger(TriggerKind::Ci, "CI failed")
                ],
                URL,
                Some("Facts."),
                None
            ),
            format!(
                "/pickup {URL} (overbridge watch: bot commented, CI failed on {URL}). Facts. Then push and stop."
            )
        );
        assert_eq!(
            prompt_for(
                &[trigger(TriggerKind::Conflict, "merge conflict")],
                URL,
                None,
                Some(&layer)
            ),
            format!(
                "/merge-main (overbridge watch: merge conflict on {URL}). `feat-2` is a layer of your stack. Move to it with `gh stack up` or `gh stack down`. Record it with the `pr_record` tool for r. Then start. Then push and stop."
            )
        );
        assert_eq!(
            prompt_for(&[trigger(TriggerKind::Ci, "CI failed")], URL, None, None),
            format!(
                "overbridge watch: CI failed on {URL}. Read the failing checks once with the `pr_checks` tool and fix them. Then push and stop."
            )
        );
    }
}
