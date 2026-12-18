//! What the automated reviewers (Copilot, `CodeRabbit`) have done on a PR (port of `src/reviewers.ts`): the status of each, and
//! the unresolved review threads each opened. Logins match as JavaScript's `/copilot/i` does, by ASCII case only.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::query::{nodes_of, obj_of, str_of};

/// A GraphQL account: its login and, when the query asked for it, its type (`Bot`, `User`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Author {
    /// The login.
    pub login: Option<String>,
    /// The GraphQL type name.
    pub kind: Option<String>,
}

impl Author {
    /// The `author` of a reply node.
    pub(crate) fn of(node: &Value) -> Self {
        let author = obj_of(node, "author");
        Self {
            login: author
                .and_then(|author| str_of(author, "login"))
                .map(str::to_owned),
            kind: author
                .and_then(|author| str_of(author, "__typename"))
                .map(str::to_owned),
        }
    }

    fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    fn login_text(&self) -> &str {
        self.login.as_deref().unwrap_or("")
    }
}

/// A review, as a status reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// Who wrote it.
    pub author: Author,
    /// `APPROVED`, `CHANGES_REQUESTED`, ...
    pub state: Option<String>,
    /// When it was submitted (ISO).
    pub submitted_at: Option<String>,
    /// Its link.
    pub url: Option<String>,
}

/// A comment, as a status reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comment {
    /// Who wrote it.
    pub author: Author,
    /// Its text.
    pub body: Option<String>,
    /// When it was written (ISO).
    pub created_at: Option<String>,
    /// Its link.
    pub url: Option<String>,
}

/// A reviewer asked for a review: a user or bot login, or a team name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// A user's or bot's login.
    pub login: Option<String>,
    /// A team's name.
    pub name: Option<String>,
}

/// A check context (a check run or a commit status), keeping only the string fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    /// Check run name.
    pub name: Option<String>,
    /// Commit status context.
    pub context: Option<String>,
    /// Check run status.
    pub status: Option<String>,
    /// Check run conclusion.
    pub conclusion: Option<String>,
    /// Commit status state.
    pub state: Option<String>,
    /// Check run link.
    pub details_url: Option<String>,
    /// Commit status link.
    pub target_url: Option<String>,
    /// When the run started (ISO).
    pub started_at: Option<String>,
}

impl Check {
    /// A check from a `contexts` node.
    pub(crate) fn of(node: &Value) -> Self {
        let own = |key: &str| str_of(node, key).map(str::to_owned);
        Self {
            name: own("name"),
            context: own("context"),
            status: own("status"),
            conclusion: own("conclusion"),
            state: own("state"),
            details_url: own("detailsUrl"),
            target_url: own("targetUrl"),
            started_at: own("startedAt"),
        }
    }

    /// The check's name, falling back to its status context.
    pub(crate) fn label(&self) -> Option<&str> {
        self.name.as_deref().or(self.context.as_deref())
    }
}

/// Unresolved review threads each automated reviewer opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unresolved {
    /// Threads Copilot opened.
    pub copilot: usize,
    /// Threads `CodeRabbit` opened.
    pub coderabbit: usize,
}

/// A review thread: whether it is resolved and who opened it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    /// Resolved.
    pub resolved: bool,
    /// The first comment's author.
    pub opener: Author,
}

impl Thread {
    /// The threads in a `reviewThreads` connection.
    pub(crate) fn all(connection: Option<&Value>) -> Vec<Self> {
        nodes_of(connection)
            .into_iter()
            .map(|thread| Self {
                resolved: thread.get("isResolved").and_then(Value::as_bool) == Some(true),
                opener: nodes_of(thread.get("comments"))
                    .first()
                    .map_or_default(|check| Author::of(check)),
            })
            .collect()
    }
}

/// What the statuses read of a PR.
#[derive(Debug, Clone, Default)]
pub struct ReviewerView {
    /// Reviewers asked.
    pub review_requests: Vec<Request>,
    /// Each reviewer's latest review.
    pub latest_reviews: Vec<Review>,
    /// The newest comments.
    pub comments: Vec<Comment>,
    /// The head commit's checks.
    pub checks: Vec<Check>,
    /// Unresolved threads each reviewer opened.
    pub unresolved: Unresolved,
}

fn is_copilot(login: &str) -> bool {
    login.to_ascii_lowercase().contains("copilot")
}

fn is_coderabbit(login: &str) -> bool {
    login.to_ascii_lowercase().contains("coderabbit")
}

const RATE_LIMITED: &str = "rate limited by coderabbit.ai";

/// `56 minutes` to `56m`, `1 hour 2 minutes` to `1h 2m`.
#[must_use]
pub fn short_duration(text: &str) -> String {
    static UNITS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (r"(?i)([0-9]+)\s*days?", "${1}d"),
            (r"(?i)([0-9]+)\s*hours?", "${1}h"),
            (r"(?i)([0-9]+)\s*minutes?", "${1}m"),
            (r"(?i)([0-9]+)\s*seconds?", "${1}s"),
            (r"(?i)\s+and\s+", " "),
        ]
        .into_iter()
        .filter_map(|(pattern, to)| Regex::new(pattern).ok().map(|re| (re, to)))
        .collect()
    });
    let out = UNITS.iter().fold(text.to_owned(), |acc, (re, to)| {
        re.replace_all(&acc, *to).into_owned()
    });
    out.trim().to_owned()
}

fn status(name: &str, state: &str, url: &str, detail: Option<String>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("name".into(), name.into());
    map.insert("state".into(), state.into());
    map.insert("url".into(), url.into());
    if let Some(found_detail) = detail {
        map.insert("detail".into(), found_detail.into());
    }
    map
}

fn review_state(review: &Review) -> &'static str {
    if review.state.as_deref() == Some("CHANGES_REQUESTED") {
        "changes"
    } else {
        "reviewed"
    }
}

/// Copilot has no check of its own, so its state is its review: landed, requested and pending, or neither.
fn copilot(view: &ReviewerView, pr: &str) -> Map<String, Value> {
    if let Some(row) = view
        .latest_reviews
        .iter()
        .find(|request| is_copilot(request.author.login_text()))
    {
        return status(
            "Copilot",
            review_state(row),
            row.url.as_deref().unwrap_or(pr),
            None,
        );
    }
    let asked = view.review_requests.iter().any(|review| {
        is_copilot(&format!(
            "{} {}",
            review.login.as_deref().unwrap_or(""),
            review.name.as_deref().unwrap_or("")
        ))
    });
    status(
        "Copilot",
        if asked { "reviewing" } else { "none" },
        pr,
        None,
    )
}

/// The text after `available in` in a rate-limit comment, as a short duration.
fn limit_wait(body: &str) -> Option<String> {
    static WAIT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)available in\s+([^*\n.]+?)\.?\s*\*\*").ok());
    let caps = WAIT.as_ref()?.captures(body)?;
    let wait = caps.get(1)?.as_str();
    (!wait.is_empty()).then(|| short_duration(wait))
}

/// `CodeRabbit` reports through a check and a summary comment: its rate-limit marker newer than its last review means it is out of
/// quota; otherwise the check says whether it is running, skipped or done.
fn code_rabbit(view: &ReviewerView, pr: &str) -> Map<String, Value> {
    let review = view
        .latest_reviews
        .iter()
        .find(|request| is_coderabbit(request.author.login_text()));
    let limit = view
        .comments
        .iter()
        .filter(|check| is_coderabbit(check.author.login_text()))
        .rfind(|comment| {
            comment
                .body
                .as_deref()
                .is_some_and(|body| body.contains(RATE_LIMITED))
        });
    if let Some(limit) = limit {
        let submitted = review
            .and_then(|review| review.submitted_at.as_deref())
            .unwrap_or("");
        if submitted.is_empty() || limit.created_at.as_deref().unwrap_or("") > submitted {
            let wait = limit_wait(limit.body.as_deref().unwrap_or(""));
            return status(
                "CodeRabbit",
                "limited",
                limit.url.as_deref().unwrap_or(pr),
                wait,
            );
        }
    }
    let check = view
        .checks
        .iter()
        .find(|check| is_coderabbit(check.label().unwrap_or("")));
    let url = check
        .and_then(|check| check.details_url.as_deref().or(check.target_url.as_deref()))
        .unwrap_or(pr);
    if let Some(row) = review {
        return status(
            "CodeRabbit",
            review_state(row),
            row.url.as_deref().unwrap_or(url),
            None,
        );
    }
    let Some(check) = check else {
        return status("CodeRabbit", "none", pr, None);
    };
    let outcome = [&check.conclusion, &check.state, &check.status]
        .into_iter()
        .filter_map(|text| text.as_deref())
        .find(|text| !text.is_empty())
        .unwrap_or("");
    let state = match outcome {
        "SUCCESS" | "PASSED" => "reviewed",
        "NEUTRAL" | "SKIPPED" => "skipped",
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" => "failed",
        _ => "reviewing",
    };
    status("CodeRabbit", state, url, None)
}

/// Unresolved threads beat every other state: they are what needs doing next.
fn flag(mut map: Map<String, Value>, unresolved: usize) -> Value {
    if unresolved > 0 {
        map.insert("state".into(), "comments".into());
        map.insert("detail".into(), unresolved.to_string().into());
    }
    Value::Object(map)
}

/// Both reviewers' statuses for a PR at `pr` (its URL). `CodeRabbit` is left out when the repo never uses it.
#[must_use]
pub fn reviewer_statuses(view: &ReviewerView, pr: &str) -> Vec<Value> {
    let rabbit = code_rabbit(view, pr);
    let rabbit_none = rabbit.get("state").and_then(Value::as_str) == Some("none");
    let mut out = vec![flag(copilot(view, pr), view.unresolved.copilot)];
    if !rabbit_none {
        out.push(flag(rabbit, view.unresolved.coderabbit));
    }
    out
}

/// Unresolved review threads per reviewer: a thread belongs to whoever opened it.
#[must_use]
pub fn count_unresolved(threads: &[Thread]) -> Unresolved {
    threads.iter().filter(|thread| !thread.resolved).fold(
        Unresolved::default(),
        |mut number, text| {
            let login = text.opener.login_text();
            if is_copilot(login) {
                number.copilot = number.copilot.saturating_add(1);
            } else if is_coderabbit(login) {
                number.coderabbit = number.coderabbit.saturating_add(1);
            }
            number
        },
    )
}

/// Whether a thread author is an automated reviewer, by GitHub's account type or by login.
fn is_bot_author(author: &Author) -> bool {
    let login = author.login_text();
    let lower = login.to_ascii_lowercase();
    !login.is_empty()
        && (author.is("Bot")
            || is_copilot(login)
            || is_coderabbit(login)
            || lower.ends_with("[bot]")
            || lower.ends_with("-bot")
            || lower == "github-actions")
}

/// Unresolved review threads opened by a person.
#[must_use]
pub fn count_human_unresolved(threads: &[Thread]) -> usize {
    threads
        .iter()
        .filter(|thread| {
            !thread.resolved
                && !thread.opener.login_text().is_empty()
                && !is_bot_author(&thread.opener)
        })
        .count()
}

/// Unresolved review threads opened by an automated reviewer (Copilot, `CodeRabbit` or any other bot).
#[must_use]
pub fn count_bot_unresolved(threads: &[Thread]) -> usize {
    threads
        .iter()
        .filter(|thread| !thread.resolved && is_bot_author(&thread.opener))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("56 minutes", "56m")]
    #[case("1 hour and 2 minutes", "1h 2m")]
    #[case("2 days 3 hours", "2d 3h")]
    #[case(" 30 seconds ", "30s")]
    fn shortens_durations(#[case] text: &str, #[case] want: &str) {
        assert_eq!(short_duration(text), want);
    }
}
