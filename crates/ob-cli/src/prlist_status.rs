//! What the automated reviewers and the checks say about a PR: the twin of `reviewerStatuses` in `src/reviewers.ts` and of
//! `failingChecks` and `pendingChecks` in `src/nudge.ts` and `src/ci-gate.ts`.
//!
//! JavaScript compares strings by UTF-16 unit and folds case by ASCII alone for these patterns, so both are reproduced
//! here rather than approximated with byte order and Unicode folding.

use std::cmp::Ordering;

use jiff::Timestamp;
use ob_prlist::{
    CheckFact, CheckOutcome, CodeRabbitState, DEFAULT_PENDING, RabbitCheck, RabbitComment,
    RabbitReview, RabbitSignals, ci_ignoring_rabbit, classify, is_rabbit_check,
};
use regress::Regex;
use serde_json::{Map, Value, json};

use crate::worklist_board::js_trim;

/// Why a PR list could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    /// TypeScript throws this message: the refresh keeps its rows and records it.
    Error(String),
    /// TypeScript must judge this reply or file.
    Unsupported,
}

/// A comment or review author: the login, and GitHub's account type when the query asked for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Author {
    pub login: Option<String>,
    pub kind: Option<String>,
}

/// One entry of `latestReviews`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    pub author: Author,
    pub state: Option<String>,
    pub submitted_at: Option<String>,
    pub url: Option<String>,
}

/// One entry of `comments`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comment {
    pub author: Author,
    pub body: Option<String>,
    pub created_at: Option<String>,
    pub url: Option<String>,
}

/// One check context of the head commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    pub name: Option<String>,
    pub context: Option<String>,
    pub status: Option<String>,
    pub conclusion: Option<String>,
    pub state: Option<String>,
    pub details_url: Option<String>,
    pub target_url: Option<String>,
    pub started_at: Option<String>,
}

/// One requested reviewer: the login of a user or bot, the name of a team.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub login: Option<String>,
    pub name: Option<String>,
}

/// What `reviewerStatuses` reads of a PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub requests: Vec<Request>,
    pub reviews: Vec<Review>,
    pub comments: Vec<Comment>,
    pub checks: Vec<Check>,
    /// Unresolved threads Copilot opened.
    pub copilot_threads: u64,
    /// Unresolved threads `CodeRabbit` opened.
    pub rabbit_threads: u64,
}

/// An unresolved-thread author, as `countUnresolved` and `isBotAuthor` read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    pub resolved: bool,
    pub login: String,
    pub kind: Option<String>,
}

/// Open threads per automated reviewer, people's and bots'.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Threads {
    pub copilot: u64,
    pub rabbit: u64,
    pub human: u64,
    pub bot: u64,
}

const RATE_LIMITED: &str = "rate limited by coderabbit.ai";

/// `pattern.test(text)` for a plain-word, case-insensitive pattern: JavaScript folds ASCII only without the `u` flag.
#[must_use]
pub fn has(text: &str, word: &str) -> bool {
    text.to_ascii_lowercase().contains(word)
}

/// `a < b` by UTF-16 unit, as JavaScript compares strings.
#[must_use]
pub fn cmp16(arg: &str, byte: &str) -> Ordering {
    arg.encode_utf16().cmp(byte.encode_utf16())
}

/// `toSorted()` on strings, without duplicates when `unique`.
#[must_use]
pub fn sorted16(mut names: Vec<String>, unique: bool) -> Vec<String> {
    names.sort_by(|arg, byte| cmp16(arg, byte));

    if unique {
        names.dedup();
    }

    names
}

/// `isBotAuthor`.
fn is_bot(login: &str, kind: Option<&str>) -> bool {
    let lower = login.to_ascii_lowercase();

    !login.is_empty()
        && (kind == Some("Bot")
            || lower.contains("copilot")
            || lower.contains("coderabbit")
            || lower.ends_with("[bot]")
            || lower.ends_with("-bot")
            || lower == "github-actions")
}

/// `countUnresolved`, `countHumanUnresolved` and `countBotUnresolved` over one PR's threads.
#[must_use]
pub fn count_threads(threads: &[Thread]) -> Threads {
    let mut out = Threads::default();

    for item in threads.iter().filter(|item| !item.resolved) {
        if has(&item.login, "copilot") {
            out.copilot = out.copilot.saturating_add(1);
        } else if has(&item.login, "coderabbit") {
            out.rabbit = out.rabbit.saturating_add(1);
        }

        if is_bot(&item.login, item.kind.as_deref()) {
            out.bot = out.bot.saturating_add(1);
        } else if !item.login.is_empty() {
            out.human = out.human.saturating_add(1);
        }
    }

    out
}

fn is_rabbit(ch: &Check) -> bool {
    is_rabbit_check(ch.name.as_deref().or(ch.context.as_deref()).unwrap_or(""))
}

/// The row's `ci` for GitHub's rollup `state`, with `CodeRabbit`'s checks left out.
#[must_use]
pub fn ci_of_checks(state: Option<&str>, checks: &[Check]) -> &'static str {
    let facts: Vec<CheckFact<'_>> = checks
        .iter()
        .map(|ch| CheckFact {
            name: ch.name.as_deref().or(ch.context.as_deref()).unwrap_or(""),
            outcome: if !failing_checks(std::slice::from_ref(ch)).is_empty() {
                CheckOutcome::Failed
            } else if running(ch) {
                CheckOutcome::Running
            } else {
                CheckOutcome::Passed
            },
        })
        .collect();

    ci_ignoring_rabbit(state, &facts)
}

/// `isRunning`.
fn running(ch: &Check) -> bool {
    ch.status.as_deref().map_or_else(
        || matches!(ch.state.as_deref(), Some("PENDING" | "EXPECTED")),
        |string| string != "COMPLETED",
    )
}

/// `pendingChecks`: the sorted, distinct names of the checks still running.
#[must_use]
pub fn pending_checks(checks: &[Check]) -> Vec<String> {
    let names = checks
        .iter()
        .filter(|ch| running(ch) && !is_rabbit(ch))
        .map(|ch| {
            ch.name
                .as_deref()
                .or(ch.context.as_deref())
                .unwrap_or("")
                .to_owned()
        })
        .collect();

    sorted16(names, true)
}

/// `failingChecks`: the sorted, distinct names of the failed checks, at most `MAX_FAILING`.
#[must_use]
pub fn failing_checks(checks: &[Check]) -> Vec<String> {
    let names = checks
        .iter()
        .filter_map(|ch| {
            let failed = ch.status.as_deref().map_or_else(
                || matches!(ch.state.as_deref(), Some("FAILURE" | "ERROR")),
                |string| {
                    string == "COMPLETED"
                        && matches!(
                            ch.conclusion.as_deref(),
                            Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED")
                        )
                },
            );
            let name = ch.name.as_deref().or(ch.context.as_deref())?;

            (failed && !name.is_empty() && !is_rabbit_check(name)).then(|| name.to_owned())
        })
        .collect();

    sorted16(names, true).into_iter().take(10).collect()
}

/// One reviewer's status before it is written as JSON.
struct Status {
    name: &'static str,
    state: &'static str,
    url: String,
    detail: Option<String>,
}

impl Status {
    fn new(name: &'static str, state: &'static str, url: &str) -> Self {
        Self {
            name,
            state,
            url: url.to_owned(),
            detail: None,
        }
    }

    fn json(&self) -> Value {
        let mut obj = Map::new();

        obj.insert("name".into(), json!(self.name));
        obj.insert("state".into(), json!(self.state));
        obj.insert("url".into(), json!(self.url));

        if let Some(dir) = &self.detail {
            obj.insert("detail".into(), json!(dir));
        }

        Value::Object(obj)
    }
}

fn login_of(arg: &Author) -> &str {
    arg.login.as_deref().unwrap_or("")
}

/// `copilot`: its review, else its pending request, else nothing.
fn copilot(view: &View, pr: &str) -> Status {
    if let Some(row) = view
        .reviews
        .iter()
        .find(|row| has(login_of(&row.author), "copilot"))
    {
        let state = if row.state.as_deref() == Some("CHANGES_REQUESTED") {
            "changes"
        } else {
            "reviewed"
        };

        return Status::new("Copilot", state, row.url.as_deref().unwrap_or(pr));
    }

    let asked = view.requests.iter().any(|row| {
        has(
            &format!(
                "{} {}",
                row.login.as_deref().unwrap_or(""),
                row.name.as_deref().unwrap_or("")
            ),
            "copilot",
        )
    });

    Status::new("Copilot", if asked { "reviewing" } else { "none" }, pr)
}

/// `shortDuration`: `56 minutes` to `56m`, `1 hour 2 minutes` to `1h 2m`.
fn short_duration(text: &str) -> Result<String, Bad> {
    let mut out = text.to_owned();

    for (pattern, unit) in [
        (r"(\d+)\s*days?", "d"),
        (r"(\d+)\s*hours?", "h"),
        (r"(\d+)\s*minutes?", "m"),
        (r"(\d+)\s*seconds?", "s"),
    ] {
        let re = Regex::with_flags(pattern, "i")
            .ok()
            .ok_or(Bad::Unsupported)?;
        let mut next = String::new();
        let mut at = 0;

        for module in re.find_iter(&out) {
            let digits = module
                .group(1)
                .and_then(|guard| out.get(guard))
                .ok_or(Bad::Unsupported)?;

            next.push_str(out.get(at..module.start()).ok_or(Bad::Unsupported)?);
            next.push_str(digits);
            next.push_str(unit);
            at = module.end();
        }
        next.push_str(out.get(at..).ok_or(Bad::Unsupported)?);
        out = next;
    }
    let and = Regex::with_flags(r"\s+and\s+", "i")
        .ok()
        .ok_or(Bad::Unsupported)?;
    let mut next = String::new();
    let mut at = 0;

    for module in and.find_iter(&out) {
        next.push_str(out.get(at..module.start()).ok_or(Bad::Unsupported)?);
        next.push(' ');
        at = module.end();
    }
    next.push_str(out.get(at..).ok_or(Bad::Unsupported)?);

    Ok(js_trim(&next).to_owned())
}

/// `codeRabbit`: what [`classify`] reads of its rate-limit comment, review and check, shown in the row's strings.
fn code_rabbit(view: &View, pr: &str) -> Result<Status, Bad> {
    let is_rabbit = |arg: &Author| has(login_of(arg), "coderabbit");
    let mut comments: Vec<&Comment> = view
        .comments
        .iter()
        .filter(|row| is_rabbit(&row.author))
        .collect();
    comments.sort_by(|left, right| {
        cmp16(
            left.created_at.as_deref().unwrap_or(""),
            right.created_at.as_deref().unwrap_or(""),
        )
    });
    let comment_rows: Vec<RabbitComment<'_>> = comments
        .iter()
        .map(|row| RabbitComment {
            body: row.body.as_deref().unwrap_or(""),
            created_at: row.created_at.as_deref().unwrap_or(""),
        })
        .collect();
    let review = view.reviews.iter().find(|row| is_rabbit(&row.author));
    let review_rows: Vec<RabbitReview<'_>> = review
        .iter()
        .map(|row| RabbitReview {
            changes_requested: row.state.as_deref() == Some("CHANGES_REQUESTED"),
            submitted_at: row.submitted_at.as_deref().unwrap_or(""),
        })
        .collect();
    let check = view.checks.iter().find(|ch| {
        has(
            ch.name.as_deref().or(ch.context.as_deref()).unwrap_or(""),
            "coderabbit",
        )
    });
    let check_row = check.map(|ch| RabbitCheck {
        status: ch.status.as_deref().unwrap_or(""),
        conclusion: ch.conclusion.as_deref().unwrap_or(""),
        state: ch.state.as_deref().unwrap_or(""),
        started_at: ch.started_at.as_deref().unwrap_or(""),
    });
    let state = classify(
        &RabbitSignals {
            comments: &comment_rows,
            reviews: &review_rows,
            check: check_row,
        },
        Timestamp::now(),
        DEFAULT_PENDING,
    );
    let check_url = check
        .and_then(|ch| ch.details_url.as_deref().or(ch.target_url.as_deref()))
        .unwrap_or(pr);
    let (name, url) = match &state {
        CodeRabbitState::Reviewed { changes_requested } => (
            if *changes_requested {
                "changes"
            } else {
                "reviewed"
            },
            review
                .and_then(|row| row.url.as_deref())
                .unwrap_or(check_url),
        ),
        CodeRabbitState::RateLimited { .. } => (
            "limited",
            comments
                .iter()
                .rfind(|row| {
                    row.body
                        .as_deref()
                        .is_some_and(|text| text.contains(RATE_LIMITED))
                })
                .and_then(|row| row.url.as_deref())
                .unwrap_or(pr),
        ),
        CodeRabbitState::Pending => ("reviewing", check_url),
        CodeRabbitState::Skipped | CodeRabbitState::Paused => ("skipped", check_url),
        CodeRabbitState::Failed => ("failed", check_url),
        CodeRabbitState::Absent => ("none", pr),
    };
    let mut status = Status::new("CodeRabbit", name, url);
    match &state {
        CodeRabbitState::RateLimited { wait: Some(text) } => {
            status.detail = Some(short_duration(text)?);
        }
        CodeRabbitState::Paused => status.detail = Some("paused".to_owned()),
        CodeRabbitState::Reviewed { .. }
        | CodeRabbitState::RateLimited { wait: None }
        | CodeRabbitState::Pending
        | CodeRabbitState::Skipped
        | CodeRabbitState::Failed
        | CodeRabbitState::Absent => {}
    }

    Ok(status)
}

/// `reviewerStatuses`: `Copilot`'s and `CodeRabbit`'s statuses for the PR at `pr`, `CodeRabbit` left out when the repo never uses it.
///
/// # Errors
///
/// Returns [`Bad`] when the `CodeRabbit` status cannot be read from the PR's reviews and comments.
pub fn reviewer_statuses(view: &View, pr: &str) -> Result<Vec<Value>, Bad> {
    let rabbit = code_rabbit(view, pr)?;
    let flag = |mut string: Status, threads: u64| {
        if threads > 0 {
            string.state = "comments";
            string.detail = Some(threads.to_string());
        }

        string
    };
    let mut out = vec![flag(copilot(view, pr), view.copilot_threads).json()];

    if rabbit.state != "none" {
        out.push(flag(rabbit, view.rabbit_threads).json());
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn user(login: &str) -> Author {
        Author {
            login: Some(login.to_owned()),
            kind: None,
        }
    }

    fn rabbit_comment(body: &str, at: &str) -> Comment {
        Comment {
            author: user("coderabbitai"),
            body: Some(body.to_owned()),
            created_at: Some(at.to_owned()),
            url: Some("c".to_owned()),
        }
    }

    #[test]
    fn a_rate_limit_comment_newer_than_the_review_reads_its_wait_in_short_form() {
        let view = View {
            comments: vec![rabbit_comment(
                "rate limited by coderabbit.ai. Available in 1 hour and 2 minutes **x**",
                "2026-01-02T00:00:00Z",
            )],
            reviews: vec![Review {
                author: user("coderabbitai"),
                submitted_at: Some("2026-01-01T00:00:00Z".to_owned()),
                ..Review::default()
            }],
            ..View::default()
        };

        assert_eq!(
            reviewer_statuses(&view, "pr").unwrap()[1],
            json!({"name":"CodeRabbit","state":"limited","url":"c","detail":"1h 2m"})
        );
    }

    #[test]
    fn open_threads_beat_every_other_state_and_a_silent_rabbit_is_left_out() {
        let view = View {
            copilot_threads: 2,
            ..View::default()
        };

        assert_eq!(
            reviewer_statuses(&view, "pr").unwrap(),
            vec![json!({"name":"Copilot","state":"comments","url":"pr","detail":"2"})]
        );
    }

    #[test]
    fn threads_are_told_apart_by_login_and_account_type() {
        let item = |login: &str, kind: Option<&str>, resolved: bool| Thread {
            resolved,
            login: login.to_owned(),
            kind: kind.map(str::to_owned),
        };
        let counts = count_threads(&[
            item("alice", None, false),
            item("copilot-pull-request-reviewer", None, false),
            item("coderabbitai", Some("Bot"), false),
            item("renovate[bot]", None, false),
            item("alice", None, true),
            item("", None, false),
        ]);

        assert_eq!(
            counts,
            Threads {
                copilot: 1,
                rabbit: 1,
                human: 1,
                bot: 3
            }
        );
    }

    #[test]
    fn checks_are_named_once_in_utf16_order() {
        let run = |name: &str, status: &str, conclusion: &str| Check {
            name: Some(name.to_owned()),
            status: Some(status.to_owned()),
            conclusion: Some(conclusion.to_owned()),
            ..Check::default()
        };
        let checks = [
            run("b", "COMPLETED", "FAILURE"),
            run("b", "COMPLETED", "TIMED_OUT"),
            run("a", "COMPLETED", "ACTION_REQUIRED"),
            run("c", "COMPLETED", "SUCCESS"),
            run("d", "IN_PROGRESS", ""),
        ];

        assert_eq!(failing_checks(&checks), vec!["a", "b"]);
        assert_eq!(pending_checks(&checks), vec!["d"]);
        assert_eq!(cmp16("\u{ffff}", "\u{10000}"), Ordering::Greater);
    }
}
