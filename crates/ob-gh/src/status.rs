//! `overbridge pr status`: the decision-ready view of a PR's context bundle (port of `src/pr-status.ts`). Pure: the bundle and a few
//! local facts in, one compact object out, with the one next step to take. It costs no GitHub call of its own.

use regex::Regex;
use serde::Serialize;

use crate::checks::{CheckBucket, FailClass, RERUN_BUDGET, classify};
use crate::context::{ContextThread, PrContext};

/// Lines of a failing check's log kept: `pr context` has the rest.
pub const STATUS_TAIL_LINES: usize = 12;

const FIRST_LINE_CUT: usize = 140;

/// Whether a watch holds the PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchState {
    /// Being watched.
    Watching,
    /// Paused.
    Paused,
    /// Not watched.
    None,
}

/// Local facts the status needs besides the bundle.
#[expect(missing_debug_implementations, reason = "holds a closure")]
pub struct StatusFacts<'a> {
    /// The repo name `overbridge` commands take.
    pub repo: &'a str,
    /// Checks that gate a merge (`ci.gates`).
    pub gates: Option<&'a Regex>,
    /// Reruns spent on a check for this commit.
    pub reruns_spent: &'a dyn Fn(&str) -> u32,
    /// Watch state.
    pub watch: WatchState,
    /// This worktree's HEAD, when its branch is the PR's claimed one.
    pub local_head: Option<&'a str>,
    /// The read was asked to go to GitHub (`--fresh`): a refresh cannot improve it.
    pub fresh: bool,
    /// Age of the bundle.
    pub age_ms: u64,
    /// Why the bundle may be older than it looks.
    pub note: Option<&'a str>,
}

/// An unresolved thread, short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusThread {
    /// Thread id.
    pub id: String,
    /// File.
    pub path: String,
    /// Line.
    pub line: Option<u64>,
    /// Outdated.
    pub outdated: bool,
    /// First line of the first comment.
    pub first: String,
}

/// The one step to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NextAction {
    /// Nothing.
    None,
    /// Merge the base in.
    MergeMain,
    /// Push.
    Push,
    /// Rerun a check.
    Rerun,
    /// Fix CI.
    FixCi,
    /// Resolve bot feedback.
    ResolveFeedback,
    /// Address a human review.
    AddressReview,
    /// Read again.
    Refresh,
    /// Check by hand.
    Verify,
    /// Wait.
    Wait,
    /// Nothing outstanding.
    Ready,
}

/// The next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusNext {
    /// What kind.
    pub action: NextAction,
    /// The exact command or skill; empty when nothing is to be done.
    pub command: String,
    /// Why.
    pub why: String,
}

/// Base facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusBase {
    /// Base branch.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// Whether conflicts were measured.
    pub known: bool,
    /// Commits behind.
    pub behind: Option<u64>,
    /// Commits ahead.
    pub ahead: Option<u64>,
    /// Conflicts.
    pub conflicts: Option<bool>,
    /// Conflicting files.
    pub files: Vec<String>,
}

/// A failed check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusFailed {
    /// Name.
    pub name: String,
    /// Class.
    pub class: FailClass,
    /// Link.
    pub link: String,
    /// Last lines of the log.
    pub log_tail: Option<String>,
    /// Reruns left.
    pub reruns_left: u32,
}

/// A gating check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusGate {
    /// Name.
    pub name: String,
    /// Bucket.
    pub bucket: CheckBucket,
}

/// Checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusChecks {
    /// Rolled-up state.
    pub rollup: String,
    /// Failed checks.
    pub failed: Vec<StatusFailed>,
    /// Gating checks.
    pub gates: Vec<StatusGate>,
    /// Pending checks that do not gate.
    pub pending: Vec<String>,
    /// How many passed.
    pub passed: usize,
}

/// Unresolved threads by who started them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusThreads {
    /// By bots.
    pub bot: Vec<StatusThread>,
    /// By people.
    pub human: Vec<StatusThread>,
}

/// A review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusReview {
    /// Who.
    pub author: String,
    /// Bot account.
    pub bot: bool,
    /// State.
    pub state: String,
}

/// Reviews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReviews {
    /// Requested and not yet given.
    pub in_flight: Vec<String>,
    /// The newest of each author.
    pub latest: Vec<StatusReview>,
}

/// The status of a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStatus {
    /// `owner/name#n`.
    pub pr: String,
    /// Title.
    pub title: String,
    /// Web address.
    pub url: String,
    /// State.
    pub state: String,
    /// Head commit.
    pub head: String,
    /// Merge state.
    pub merge_state_status: String,
    /// Base facts.
    pub base: StatusBase,
    /// This worktree's HEAD is the PR's head; none when it does not hold the PR's branch.
    pub pushed: Option<bool>,
    /// Checks.
    pub checks: StatusChecks,
    /// Unresolved threads.
    pub threads: StatusThreads,
    /// Reviews.
    pub reviews: StatusReviews,
    /// Watch state.
    pub watch: WatchState,
    /// Age of the bundle.
    pub age_seconds: u64,
    /// The next step.
    pub next: StatusNext,
    /// What GitHub's page size cut short.
    pub truncated: Vec<String>,
    /// Why the bundle may be older than it looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn first_line(s: &str) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    if line.encode_utf16().count() <= FIRST_LINE_CUT {
        return line.to_owned();
    }
    let mut units = 0;
    let mut out = String::new();
    for c in line.chars() {
        units += c.len_utf16();
        if units > FIRST_LINE_CUT {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

fn thread_of(t: &ContextThread) -> StatusThread {
    StatusThread {
        id: t.id.clone(),
        path: t.path.clone(),
        line: t.line,
        outdated: t.outdated,
        first: first_line(t.comments.first().map_or("", |c| c.body.as_str())),
    }
}

fn latest_reviews(b: &PrContext) -> Vec<StatusReview> {
    let mut last: Vec<&crate::context::ContextReview> = Vec::new();
    for r in &b.reviews {
        let held = last.iter().position(|h| h.author == r.author);
        if r.state == "COMMENTED"
            && let Some(i) = held
            && last.get(i).is_some_and(|h| h.state != "COMMENTED")
        {
            continue;
        }
        if let Some(i) = held {
            last.remove(i);
        }
        last.push(r);
    }
    last.into_iter()
        .map(|r| StatusReview {
            author: r.author.clone(),
            bot: r.bot,
            state: r.state.clone(),
        })
        .collect()
}

fn context_command(b: &PrContext, f: &StatusFacts<'_>) -> String {
    format!("overbridge pr context {} --pr {}", f.repo, b.pr)
}

/// `s` as one shell word: a check name is set by whoever can add a check to the PR, so it is never put in a command bare or double-quoted.
#[must_use]
pub fn shell_word(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn done(action: NextAction, why: impl Into<String>, command: impl Into<String>) -> StatusNext {
    StatusNext {
        action,
        command: command.into(),
        why: why.into(),
    }
}

/// The one step to take, from the first rule that matches. Order matters: what blocks the rest comes first.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one flat rule list, read top to bottom"
)]
pub fn next_of(s: &PrStatus, b: &PrContext, f: &StatusFacts<'_>) -> StatusNext {
    if s.state != "OPEN" {
        return done(
            NextAction::None,
            format!("the PR is {}", s.state.to_lowercase()),
            "",
        );
    }
    // DIRTY is GitHub's own word for a conflict, so it counts when the server could not measure one
    if s.base.conflicts == Some(true) || s.merge_state_status == "DIRTY" {
        let why = if s.base.files.is_empty() {
            format!("GitHub reports a conflict with {}", s.base.ref_)
        } else {
            format!("the base conflicts in {}", s.base.files.join(", "))
        };
        return done(NextAction::MergeMain, why, "/merge-main");
    }
    // behind alone is not a step: only a repo that requires an up-to-date branch reports BEHIND
    if s.merge_state_status == "BEHIND" {
        let by = s
            .base
            .behind
            .filter(|n| *n > 0)
            .map_or_else(String::new, |n| format!(" by {n}"));
        return done(
            NextAction::MergeMain,
            format!(
                "the branch is behind {}{by} and the repo requires it up to date",
                s.base.ref_
            ),
            "/merge-main",
        );
    }
    if s.pushed == Some(false) {
        return done(
            NextAction::Push,
            "this worktree's HEAD is not the PR's head",
            "git push",
        );
    }
    if let Some(infra) = s
        .checks
        .failed
        .iter()
        .find(|c| c.class == FailClass::Infra && c.reruns_left > 0)
    {
        return done(
            NextAction::Rerun,
            format!(
                "{} failed on infrastructure; {} rerun(s) left",
                infra.name, infra.reruns_left
            ),
            format!(
                "overbridge ci rerun {} --pr {} --check {}",
                f.repo,
                b.pr,
                shell_word(&infra.name)
            ),
        );
    }
    if let Some(failed) = s.checks.failed.first() {
        let class = match failed.class {
            FailClass::Infra => "infra",
            FailClass::Fail => "fail",
            FailClass::Cancel => "cancel",
        };
        return done(
            NextAction::FixCi,
            format!(
                "{} failed ({class}); {} failing",
                failed.name,
                s.checks.failed.len()
            ),
            format!("overbridge ci logs {} --pr {} --failed", f.repo, b.pr),
        );
    }
    if !s.threads.bot.is_empty() {
        return done(
            NextAction::ResolveFeedback,
            format!("{} unresolved bot thread(s)", s.threads.bot.len()),
            "/resolve-feedback",
        );
    }
    if !s.threads.human.is_empty() {
        return done(
            NextAction::AddressReview,
            format!(
                "{} unresolved human thread(s): fix the code, leave the threads to the reviewer",
                s.threads.human.len()
            ),
            context_command(b, f),
        );
    }
    if let Some(changes) = s
        .reviews
        .latest
        .iter()
        .find(|r| !r.bot && r.state == "CHANGES_REQUESTED")
    {
        return done(
            NextAction::AddressReview,
            format!("{} requested changes", changes.author),
            context_command(b, f),
        );
    }
    let gating: Vec<&str> = s
        .checks
        .gates
        .iter()
        .filter(|g| g.bucket == CheckBucket::Pending)
        .map(|g| g.name.as_str())
        .collect();
    let waiting: Vec<String> = [
        (!s.checks.pending.is_empty())
            .then(|| format!("{} check(s) pending", s.checks.pending.len())),
        (!gating.is_empty()).then(|| format!("gate(s) pending: {}", gating.join(", "))),
        (!s.reviews.in_flight.is_empty())
            .then(|| format!("review in flight from {}", s.reviews.in_flight.join(", "))),
        (s.merge_state_status == "UNKNOWN")
            .then(|| "GitHub has not computed the merge state".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !waiting.is_empty() {
        return done(NextAction::Wait, waiting.join("; "), "");
    }
    // an answer built on a cut-short or stale read must not read as "ready": one fresh read when that can help, then the facts to check by hand
    let stale = f.note.is_some_and(|n| n.starts_with("stale"));
    if stale && !f.fresh {
        return done(
            NextAction::Refresh,
            "the bundle is stale",
            format!("overbridge pr status {} --pr {} --fresh", f.repo, b.pr),
        );
    }
    if !s.truncated.is_empty() || stale {
        let what = if s.truncated.is_empty() {
            format!("GitHub could not be read again ({})", f.note.unwrap_or(""))
        } else {
            format!("GitHub's reply was cut short ({})", s.truncated.join(", "))
        };
        return done(
            NextAction::Verify,
            format!("{what}, so nothing can be called ready: check the rest by hand"),
            context_command(b, f),
        );
    }
    if s.merge_state_status == "BLOCKED" {
        return done(
            NextAction::Wait,
            "checks pass and no thread is open; the PR is blocked on an approval or a rule",
            "",
        );
    }
    done(NextAction::Ready, "nothing is outstanding", "")
}

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    lines
        .get(lines.len().saturating_sub(n)..)
        .unwrap_or_default()
        .join("\n")
}

/// The status of `b`.
#[must_use]
pub fn status_of(b: &PrContext, f: &StatusFacts<'_>) -> PrStatus {
    let c = &b.conflict;
    let is_gate = |name: &str| f.gates.is_some_and(|g| g.is_match(name));
    let failed = b
        .rows
        .iter()
        .filter(|r| matches!(r.bucket, CheckBucket::Fail | CheckBucket::Cancel))
        .map(|r| {
            let tail = b
                .failing
                .iter()
                .find(|x| x.link == r.link && x.name == r.name)
                .and_then(|k| k.log_tail.as_deref());
            StatusFailed {
                name: r.name.clone(),
                class: classify(r.bucket, tail.unwrap_or("")),
                link: r.link.clone(),
                log_tail: tail.map(|t| last_lines(t, STATUS_TAIL_LINES)),
                reruns_left: RERUN_BUDGET.saturating_sub((f.reruns_spent)(&r.name)),
            }
        })
        .collect();
    let mut status = PrStatus {
        pr: format!("{}#{}", b.slug, b.pr),
        title: b.title.clone(),
        url: b.url.clone(),
        state: b.state.clone(),
        head: b.head_sha.clone(),
        merge_state_status: b.merge_state_status.clone(),
        base: StatusBase {
            ref_: b.base_ref.clone(),
            known: c.known,
            behind: c.behind,
            ahead: c.ahead,
            conflicts: c.conflicts,
            files: c.files.clone().unwrap_or_default(),
        },
        pushed: f.local_head.map(|h| h == b.head_sha),
        checks: StatusChecks {
            rollup: b.checks.clone(),
            failed,
            gates: b
                .rows
                .iter()
                .filter(|r| is_gate(&r.name))
                .map(|r| StatusGate {
                    name: r.name.clone(),
                    bucket: r.bucket,
                })
                .collect(),
            pending: b
                .rows
                .iter()
                .filter(|r| r.bucket == CheckBucket::Pending && !is_gate(&r.name))
                .map(|r| r.name.clone())
                .collect(),
            passed: b
                .rows
                .iter()
                .filter(|r| r.bucket == CheckBucket::Pass)
                .count(),
        },
        threads: StatusThreads {
            bot: b.threads.iter().filter(|t| t.bot).map(thread_of).collect(),
            human: b.threads.iter().filter(|t| !t.bot).map(thread_of).collect(),
        },
        reviews: StatusReviews {
            in_flight: b.requested.iter().map(|r| r.login.clone()).collect(),
            latest: latest_reviews(b),
        },
        watch: f.watch,
        age_seconds: (f.age_ms + 500) / 1000,
        next: done(NextAction::None, "", ""),
        truncated: b.truncated.clone(),
        note: f.note.filter(|n| !n.is_empty()).map(str::to_owned),
    };
    status.next = next_of(&status, b, f);
    status
}
