//! `overbridge pr status`: a PR context bundle plus local facts in, one compact object with the next step out. Pure; no GitHub call of its own.

use crate::status::{
    NextAction, PrStatus, StatusBase, StatusChecks, StatusFacts, StatusFailed, StatusGate,
    StatusNext, StatusReview, StatusReviews, StatusThread, StatusThreads,
};
use ob_prlist::Bots;
use ob_shellview::quoted;

use std::sync::LazyLock;

use regex::Regex;

use crate::checks::{CheckBucket, FailClass};
use crate::context::{ContextThread, PrContext};

/// Reruns of one check on one commit before its failure is reported as real.
pub const RERUN_BUDGET: u32 = 2;

const INFRA_PATTERNS: [&str; 8] = [
    r"(?i)\bETIMEDOUT\b|\bECONNRESET\b|\bECONNREFUSED\b|\bEAI_AGAIN\b|socket hang up",
    r"(?i)\b(?:HTTP/[\d.]+\s+|status(?: code)?:?\s*|error:?\s*)5\d\d\b",
    r"(?i)\b50[234]\s+(?:Bad Gateway|Service Unavailable|Gateway Time-?out)",
    r"(?i)the runner has received a shutdown signal|lost communication with the server|runner .* (?:was )?(?:lost|disconnected)",
    r"(?i)operation was canceled|the job was canceled because",
    r"(?i)API rate limit exceeded|secondary rate limit",
    r"(?i)Unable to (?:download|resolve|connect)|Could not resolve host|Temporary failure in name resolution|TLS handshake timeout",
    r"(?i)No space left on device",
];

static INFRA: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    INFRA_PATTERNS
        .iter()
        .filter_map(|pattern| Regex::new(pattern).ok())
        .collect()
});

/// Whether a failed check's log tail reads as infrastructure rather than this branch's code. Conservative: no match is `fail`.
#[must_use]
fn looks_infra(tail: &str) -> bool {
    INFRA.iter().any(|re| re.is_match(tail))
}

/// The class of a failed row: `cancel` for a cancelled run, `infra` when its log tail looks like it, else `fail`.
#[must_use]
fn classify(bucket: CheckBucket, tail: &str) -> FailClass {
    if bucket == CheckBucket::Cancel {
        FailClass::Cancel
    } else if looks_infra(tail) {
        FailClass::Infra
    } else {
        FailClass::Fail
    }
}

/// Lines of a failing check's log kept: `pr context` has the rest.
const STATUS_TAIL_LINES: usize = 12;

const FIRST_LINE_CUT: usize = 140;

fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    if line.encode_utf16().count() <= FIRST_LINE_CUT {
        return line.to_owned();
    }
    let mut units = 0_usize;
    let mut out = String::new();
    for ch in line.chars() {
        units = units.saturating_add(ch.len_utf16());
        if units > FIRST_LINE_CUT {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

fn thread_of(context_thread: &ContextThread) -> StatusThread {
    StatusThread {
        id: context_thread.id.clone(),
        path: context_thread.path.clone(),
        line: context_thread.line,
        outdated: context_thread.outdated,
        first: first_line(
            context_thread
                .comments
                .first()
                .map_or("", |comment| comment.body.as_str()),
        ),
    }
}

fn latest_reviews(pr_context: &PrContext) -> Vec<StatusReview> {
    let mut last: Vec<&crate::ContextReview> = Vec::new();
    for row in &pr_context.reviews {
        let held = last.iter().position(|latest| latest.author == row.author);
        if row.state == "COMMENTED"
            && let Some(index) = held
            && last
                .get(index)
                .is_some_and(|head| head.state != "COMMENTED")
        {
            continue;
        }
        if let Some(index) = held {
            last.remove(index);
        }
        last.push(row);
    }
    last.into_iter()
        .map(|review| StatusReview {
            author: review.author.clone(),
            bot: review.bot,
            state: review.state.clone(),
        })
        .collect()
}

fn context_command(pr_context: &PrContext, status_facts: &StatusFacts<'_>) -> String {
    format!(
        "overbridge pr context {} --pr {}",
        status_facts.repo, pr_context.pr
    )
}

fn done(action: NextAction, why: impl Into<String>, command: impl Into<String>) -> StatusNext {
    StatusNext {
        action,
        command: command.into(),
        why: why.into(),
    }
}

/// The step when the base blocks the PR: a conflict, a required update, or an unpushed head.
fn base_next(pr_status: &PrStatus) -> Option<StatusNext> {
    // DIRTY is GitHub's own word for a conflict, so it counts when the server could not measure one
    if pr_status.base.conflicts == Some(true) || pr_status.merge_state_status == "DIRTY" {
        let why = if pr_status.base.files.is_empty() {
            format!("GitHub reports a conflict with {}", pr_status.base.ref_)
        } else {
            format!("the base conflicts in {}", pr_status.base.files.join(", "))
        };
        return Some(done(NextAction::MergeMain, why, "/merge-main"));
    }
    // behind alone is not a step: only a repo that requires an up-to-date branch reports BEHIND
    if pr_status.merge_state_status == "BEHIND" {
        let by = pr_status
            .base
            .behind
            .filter(|number| *number > 0)
            .map_or_else(String::new, |number| format!(" by {number}"));
        return Some(done(
            NextAction::MergeMain,
            format!(
                "the branch is behind {}{by} and the repo requires it up to date",
                pr_status.base.ref_
            ),
            "/merge-main",
        ));
    }
    (pr_status.pushed == Some(false)).then(|| {
        done(
            NextAction::Push,
            "this worktree's HEAD is not the PR's head",
            "git push",
        )
    })
}

/// The step when a check failed: rerun an infrastructure failure, else fix the first failure.
fn failed_check_next(
    pr_status: &PrStatus,
    pr_context: &PrContext,
    status_facts: &StatusFacts<'_>,
) -> Option<StatusNext> {
    if let Some(infra) = pr_status
        .checks
        .failed
        .iter()
        .find(|check| check.class == FailClass::Infra && check.reruns_left > 0)
    {
        return Some(done(
            NextAction::Rerun,
            format!(
                "{} failed on infrastructure. {} rerun(s) left",
                infra.name, infra.reruns_left
            ),
            format!(
                "overbridge ci rerun {} --pr {} --check {}",
                status_facts.repo,
                pr_context.pr,
                quoted(&infra.name)
            ),
        ));
    }
    let failed = pr_status.checks.failed.first()?;
    let class = match failed.class {
        FailClass::Infra => "infra",
        FailClass::Fail => "fail",
        FailClass::Cancel => "cancel",
    };
    Some(done(
        NextAction::FixCi,
        format!(
            "{} failed ({class}); {} failing",
            failed.name,
            pr_status.checks.failed.len()
        ),
        format!(
            "overbridge ci logs {} --pr {} --failed",
            status_facts.repo, pr_context.pr
        ),
    ))
}

/// The step when a review thread is open or a human asked for changes.
fn review_next(
    pr_status: &PrStatus,
    pr_context: &PrContext,
    status_facts: &StatusFacts<'_>,
) -> Option<StatusNext> {
    if !pr_status.threads.bot.is_empty() {
        return Some(done(
            NextAction::ResolveFeedback,
            format!("{} unresolved bot thread(s)", pr_status.threads.bot.len()),
            "/pickup",
        ));
    }
    if !pr_status.threads.human.is_empty() {
        return Some(done(
            NextAction::AddressReview,
            format!(
                "{} unresolved human thread(s). Fix the code. Leave the threads to the reviewer.",
                pr_status.threads.human.len()
            ),
            context_command(pr_context, status_facts),
        ));
    }
    let changes = pr_status
        .reviews
        .latest
        .iter()
        .find(|row| !row.bot && row.state == "CHANGES_REQUESTED")?;
    Some(done(
        NextAction::AddressReview,
        format!("{} requested changes", changes.author),
        context_command(pr_context, status_facts),
    ))
}

/// The step when something is still running: checks, gates, a review, or GitHub's own merge state.
fn waiting_next(pr_status: &PrStatus) -> Option<StatusNext> {
    let gating: Vec<&str> = pr_status
        .checks
        .gates
        .iter()
        .filter(|check| check.bucket == CheckBucket::Pending)
        .map(|check| check.name.as_str())
        .collect();
    let waiting: Vec<String> = [
        (!pr_status.checks.pending.is_empty())
            .then(|| format!("{} check(s) pending", pr_status.checks.pending.len())),
        (!gating.is_empty()).then(|| format!("gate(s) pending: {}", gating.join(", "))),
        (!pr_status.reviews.in_flight.is_empty()).then(|| {
            format!(
                "review in flight from {}",
                pr_status.reviews.in_flight.join(", ")
            )
        }),
        (pr_status.merge_state_status == "UNKNOWN")
            .then(|| "GitHub has not computed the merge state".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!waiting.is_empty()).then(|| done(NextAction::Wait, waiting.join("; "), ""))
}

/// The step when the read is stale or cut short, so nothing can be called ready.
fn unverified_next(
    pr_status: &PrStatus,
    pr_context: &PrContext,
    status_facts: &StatusFacts<'_>,
) -> Option<StatusNext> {
    // an answer built on a cut-short or stale read must not read as "ready": one fresh read when that can help, then the facts to check by hand
    let stale = status_facts
        .note
        .is_some_and(|note| note.starts_with("stale"));
    if stale && !status_facts.fresh {
        return Some(done(
            NextAction::Refresh,
            "the bundle is stale",
            format!(
                "overbridge pr status {} --pr {} --fresh",
                status_facts.repo, pr_context.pr
            ),
        ));
    }
    if pr_status.truncated.is_empty() && !stale {
        return None;
    }
    let what = if pr_status.truncated.is_empty() {
        format!(
            "GitHub could not be read again ({})",
            status_facts.note.unwrap_or("")
        )
    } else {
        format!(
            "GitHub's reply was cut short ({})",
            pr_status.truncated.join(", ")
        )
    };
    Some(done(
        NextAction::Verify,
        format!("{what}, so nothing can be called ready. Check the rest by hand."),
        context_command(pr_context, status_facts),
    ))
}

/// The step when nothing is open: blocked on a rule, or ready.
fn settled_next(pr_status: &PrStatus) -> StatusNext {
    if pr_status.merge_state_status == "BLOCKED" {
        return done(
            NextAction::Wait,
            "checks pass and no thread is open. The PR is blocked on an approval or a rule",
            "",
        );
    }
    done(NextAction::Ready, "nothing is outstanding", "")
}

/// The one step to take, from the first rule that matches. Order matters: what blocks the rest comes first.
#[must_use]
pub fn next_of(
    pr_status: &PrStatus,
    pr_context: &PrContext,
    status_facts: &StatusFacts<'_>,
) -> StatusNext {
    if pr_status.state != "OPEN" {
        return done(
            NextAction::None,
            format!("the PR is {}", pr_status.state.to_lowercase()),
            "",
        );
    }
    base_next(pr_status)
        .or_else(|| failed_check_next(pr_status, pr_context, status_facts))
        .or_else(|| review_next(pr_status, pr_context, status_facts))
        .or_else(|| waiting_next(pr_status))
        .or_else(|| unverified_next(pr_status, pr_context, status_facts))
        .unwrap_or_else(|| settled_next(pr_status))
}

fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    lines
        .get(lines.len().saturating_sub(count)..)
        .unwrap_or_default()
        .join("\n")
}

/// Names of the running checks that hold the PR: gates and the advisory `CodeRabbit` check do not.
fn pending_names(
    bots: Bots,
    pr_context: &PrContext,
    is_gate: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    pr_context
        .rows
        .iter()
        .filter(|check| {
            check.bucket == CheckBucket::Pending
                && !is_gate(&check.name)
                && !bots.is_advisory(&check.name)
        })
        .map(|check| check.name.clone())
        .collect()
}

/// The status of `b`.
#[must_use]
pub fn status_of(pr_context: &PrContext, status_facts: &StatusFacts<'_>) -> PrStatus {
    let conflict = &pr_context.conflict;
    let is_gate = |name: &str| {
        status_facts
            .gates
            .is_some_and(|gate| gate.find(name).is_some())
    };
    let failed = pr_context
        .rows
        .iter()
        .filter(|check| matches!(check.bucket, CheckBucket::Fail | CheckBucket::Cancel))
        .map(|review| {
            let tail = pr_context
                .failing
                .iter()
                .find(|other| other.link == review.link && other.name == review.name)
                .and_then(|check| check.log_tail.as_deref());
            StatusFailed {
                name: review.name.clone(),
                class: classify(review.bucket, tail.unwrap_or("")),
                link: review.link.clone(),
                log_tail: tail.map(|tail_text| last_lines(tail_text, STATUS_TAIL_LINES)),
                reruns_left: RERUN_BUDGET.saturating_sub((status_facts.reruns_spent)(&review.name)),
            }
        })
        .collect();
    let mut status = PrStatus {
        pr: format!("{}#{}", pr_context.slug, pr_context.pr),
        title: pr_context.title.clone(),
        url: pr_context.url.clone(),
        state: pr_context.state.clone(),
        head: pr_context.head_sha.clone(),
        merge_state_status: pr_context.merge_state_status.clone(),
        base: StatusBase {
            ref_: pr_context.base_ref.clone(),
            known: conflict.known,
            behind: conflict.behind,
            ahead: conflict.ahead,
            conflicts: conflict.conflicts,
            files: conflict.files.clone().unwrap_or_default(),
        },
        pushed: status_facts
            .local_head
            .map(|head| head == pr_context.head_sha),
        checks: StatusChecks {
            rollup: pr_context.checks.clone(),
            failed,
            gates: pr_context
                .rows
                .iter()
                .filter(|check| is_gate(&check.name))
                .map(|row| StatusGate {
                    name: row.name.clone(),
                    bucket: row.bucket,
                })
                .collect(),
            pending: pending_names(status_facts.bots, pr_context, &is_gate),
            passed: pr_context
                .rows
                .iter()
                .filter(|check| check.bucket == CheckBucket::Pass)
                .count(),
        },
        threads: StatusThreads {
            bot: pr_context
                .threads
                .iter()
                .filter(|thread| thread.bot)
                .map(thread_of)
                .collect(),
            human: pr_context
                .threads
                .iter()
                .filter(|thread| !thread.bot)
                .map(thread_of)
                .collect(),
        },
        reviews: StatusReviews {
            in_flight: pr_context
                .requested
                .iter()
                .filter(|request| !status_facts.bots.is_advisory(&request.login))
                .map(|request| request.login.clone())
                .collect(),
            latest: latest_reviews(pr_context),
        },
        watch: status_facts.watch,
        age_seconds: status_facts.age_ms.saturating_add(500) / 1000,
        next: done(NextAction::None, "", ""),
        truncated: pr_context.truncated.clone(),
        note: status_facts
            .note
            .filter(|note| !note.is_empty())
            .map(str::to_owned),
    };
    status.next = next_of(&status, pr_context, status_facts);
    status
}
