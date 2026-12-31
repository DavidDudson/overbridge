//! Automated reviewers (Copilot, `CodeRabbit`) on a PR: who is a bot, each reviewer's status and the unresolved
//! threads. Login matching ignores ASCII case only.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::coderabbit::{
    CodeRabbitState, DEFAULT_PENDING, RATE_LIMIT_MARKER, RabbitCheck, RabbitComment, RabbitReview,
    RabbitSignals, classify, short_duration,
};

/// Reads one bot's status off a PR; `None` when the bot never showed up.
pub type Status = fn(&ReviewerView, &str, Timestamp) -> Option<Map<String, Value>>;

/// A reviewer with a status of its own: one row of [`Bot::ALL`].
#[derive(Debug, Clone, Copy)]
pub struct Bot {
    /// Keys [`Unresolved`] and the request report; a login or check name that holds it is this reviewer's.
    pub id: &'static str,
    /// The name rows, served counts and stored state carry.
    pub name: &'static str,
    /// Its running review is never waited for.
    pub advisory: bool,
    /// Reads this bot's status off a PR.
    pub status: Status,
}

impl Bot {
    /// The Copilot PR reviewer.
    pub const COPILOT: Self = Self {
        id: "copilot",
        name: "Copilot",
        advisory: false,
        status: copilot,
    };
    /// `CodeRabbit`.
    pub const CODE_RABBIT: Self = Self {
        id: "coderabbit",
        name: "CodeRabbit",
        advisory: true,
        status: code_rabbit,
    };
    /// Every bot, in the order rows and counts list them.
    pub const ALL: [Self; 2] = [Self::COPILOT, Self::CODE_RABBIT];

    /// Whether a login or check name is this reviewer's.
    #[must_use]
    pub fn matches(self, text: &str) -> bool {
        text.to_ascii_lowercase().contains(self.id)
    }

    /// The reviewer a login belongs to.
    #[must_use]
    pub fn of(login: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|bot| bot.matches(login))
    }

    /// The reviewer a row's `name` names.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|bot| bot.name == name)
    }
}

/// Whether a thread author is automated, by account type or by login.
fn is_bot(login: &str, kind: Option<&str>) -> bool {
    let lower = login.to_ascii_lowercase();
    !login.is_empty()
        && (kind == Some("Bot")
            || Bot::of(login).is_some()
            || lower.ends_with("[bot]")
            || lower.ends_with("-bot")
            || lower == "github-actions")
}

/// A GraphQL account: its login and, when the query asked for it, its type (`Bot`, `User`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Author {
    /// The login.
    pub login: Option<String>,
    /// The GraphQL type name.
    pub kind: Option<String>,
}

impl Author {
    /// The login, empty when there is none.
    #[must_use]
    pub fn login_text(&self) -> &str {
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
    /// The check's name, falling back to its status context.
    #[must_use]
    pub fn label(&self) -> Option<&str> {
        self.name.as_deref().or(self.context.as_deref())
    }
}

/// A review thread: whether it is resolved and who opened it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    /// Resolved.
    pub resolved: bool,
    /// The first comment's author.
    pub opener: Author,
}

/// Unresolved review threads each automated reviewer opened, by [`Bot::id`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unresolved(BTreeMap<&'static str, u64>);

impl Unresolved {
    /// How many `bot` opened.
    #[must_use]
    pub fn of(&self, bot: Bot) -> u64 {
        self.0.get(bot.id).copied().unwrap_or(0)
    }
}

impl FromIterator<(Bot, u64)> for Unresolved {
    fn from_iter<I: IntoIterator<Item = (Bot, u64)>>(counts: I) -> Self {
        Self(
            counts
                .into_iter()
                .map(|(bot, count)| (bot.id, count))
                .collect(),
        )
    }
}

/// A PR's unresolved threads by who opened them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Threads {
    /// Per reviewer.
    pub unresolved: Unresolved,
    /// Opened by a person.
    pub human: u64,
    /// Opened by any bot.
    pub bot: u64,
}

/// Counts the unresolved threads: a thread belongs to whoever opened it.
#[must_use]
pub fn count_threads(threads: &[Thread]) -> Threads {
    threads
        .iter()
        .filter(|thread| !thread.resolved)
        .fold(Threads::default(), |mut out, thread| {
            let login = thread.opener.login_text();
            if let Some(bot) = Bot::of(login) {
                let count = out.unresolved.0.entry(bot.id).or_default();
                *count = count.saturating_add(1);
            }
            if is_bot(login, thread.opener.kind.as_deref()) {
                out.bot = out.bot.saturating_add(1);
            } else if !login.is_empty() {
                out.human = out.human.saturating_add(1);
            }
            out
        })
}

/// What the statuses read of a PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

fn status(bot: Bot, state: &str, url: &str, detail: Option<String>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("name".into(), bot.name.into());
    map.insert("state".into(), state.into());
    map.insert("url".into(), url.into());
    if let Some(found) = detail {
        map.insert("detail".into(), found.into());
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

#[expect(clippy::unnecessary_wraps, reason = "a `Status` may return `None`")]
/// Copilot has no check of its own, so its state is its review: landed, requested and pending, or neither.
fn copilot(view: &ReviewerView, pr: &str, _now: Timestamp) -> Option<Map<String, Value>> {
    if let Some(row) = view
        .latest_reviews
        .iter()
        .find(|row| Bot::COPILOT.matches(row.author.login_text()))
    {
        return Some(status(
            Bot::COPILOT,
            review_state(row),
            row.url.as_deref().unwrap_or(pr),
            None,
        ));
    }
    let asked = view.review_requests.iter().any(|row| {
        Bot::COPILOT.matches(&format!(
            "{} {}",
            row.login.as_deref().unwrap_or(""),
            row.name.as_deref().unwrap_or("")
        ))
    });
    Some(status(
        Bot::COPILOT,
        if asked { "reviewing" } else { "none" },
        pr,
        None,
    ))
}

/// `CodeRabbit` reports through a check and a summary comment; [`classify`] reads both. None when it never showed up.
fn code_rabbit(view: &ReviewerView, pr: &str, now: Timestamp) -> Option<Map<String, Value>> {
    let ours = |author: &Author| Bot::CODE_RABBIT.matches(author.login_text());
    let mut comments: Vec<&Comment> = view
        .comments
        .iter()
        .filter(|row| ours(&row.author))
        .collect();
    comments.sort_by(|left, right| left.created_at.cmp(&right.created_at));
    let comment_rows: Vec<RabbitComment<'_>> = comments
        .iter()
        .map(|row| RabbitComment {
            body: row.body.as_deref().unwrap_or(""),
            created_at: row.created_at.as_deref().unwrap_or(""),
        })
        .collect();
    let review = view.latest_reviews.iter().find(|row| ours(&row.author));
    let review_rows: Vec<RabbitReview<'_>> = review
        .iter()
        .map(|row| RabbitReview {
            changes_requested: row.state.as_deref() == Some("CHANGES_REQUESTED"),
            submitted_at: row.submitted_at.as_deref().unwrap_or(""),
        })
        .collect();
    let check = view
        .checks
        .iter()
        .find(|check| Bot::CODE_RABBIT.matches(check.label().unwrap_or("")));
    let check_row = check.map(|row| RabbitCheck {
        status: row.status.as_deref().unwrap_or(""),
        conclusion: row.conclusion.as_deref().unwrap_or(""),
        state: row.state.as_deref().unwrap_or(""),
        started_at: row.started_at.as_deref().unwrap_or(""),
    });
    let state = classify(
        &RabbitSignals {
            comments: &comment_rows,
            reviews: &review_rows,
            check: check_row,
        },
        now,
        DEFAULT_PENDING,
    );
    let check_url = check
        .and_then(|row| row.details_url.as_deref().or(row.target_url.as_deref()))
        .unwrap_or(pr);
    let (name, url, detail) = match &state {
        CodeRabbitState::Reviewed { changes_requested } => (
            if *changes_requested {
                "changes"
            } else {
                "reviewed"
            },
            review
                .and_then(|row| row.url.as_deref())
                .unwrap_or(check_url),
            None,
        ),
        CodeRabbitState::RateLimited { wait } => (
            "limited",
            comments
                .iter()
                .rfind(|row| {
                    row.body
                        .as_deref()
                        .is_some_and(|body| body.contains(RATE_LIMIT_MARKER))
                })
                .and_then(|row| row.url.as_deref())
                .unwrap_or(pr),
            wait.as_deref().map(short_duration),
        ),
        CodeRabbitState::Pending => ("reviewing", check_url, None),
        CodeRabbitState::Skipped => ("skipped", check_url, None),
        CodeRabbitState::Paused => ("skipped", check_url, Some("paused".to_owned())),
        CodeRabbitState::Failed => ("failed", check_url, None),
        CodeRabbitState::Absent => return None,
    };
    Some(status(Bot::CODE_RABBIT, name, url, detail))
}

/// Unresolved threads beat every other state: they are what needs doing next.
fn flag(mut map: Map<String, Value>, unresolved: u64) -> Value {
    if unresolved > 0 {
        map.insert("state".into(), "comments".into());
        map.insert("detail".into(), unresolved.to_string().into());
    }
    Value::Object(map)
}

/// Each bot's status for the PR at `pr` (its URL), judged at `now`. A bot that never showed up is left out.
#[must_use]
pub fn reviewer_statuses(view: &ReviewerView, pr: &str, now: Timestamp) -> Vec<Value> {
    Bot::ALL
        .into_iter()
        .filter_map(|bot| (bot.status)(view, pr, now).map(|row| flag(row, view.unresolved.of(bot))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn user(login: &str) -> Author {
        Author {
            login: Some(login.to_owned()),
            kind: None,
        }
    }

    fn now() -> Timestamp {
        "2026-01-03T00:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_rate_limit_comment_newer_than_the_review_reads_its_wait_in_short_form() {
        let view = ReviewerView {
            comments: vec![Comment {
                author: user("coderabbitai"),
                body: Some(
                    "rate limited by coderabbit.ai. Available in 1 hour and 2 minutes **x**"
                        .to_owned(),
                ),
                created_at: Some("2026-01-02T00:00:00Z".to_owned()),
                url: Some("c".to_owned()),
            }],
            latest_reviews: vec![Review {
                author: user("coderabbitai"),
                submitted_at: Some("2026-01-01T00:00:00Z".to_owned()),
                ..Review::default()
            }],
            ..ReviewerView::default()
        };

        assert_eq!(
            reviewer_statuses(&view, "pr", now())[1],
            json!({"name":"CodeRabbit","state":"limited","url":"c","detail":"1h 2m"})
        );
    }

    #[test]
    fn open_threads_beat_every_other_state_and_a_silent_rabbit_is_left_out() {
        let view = ReviewerView {
            unresolved: Unresolved::from_iter([(Bot::COPILOT, 2), (Bot::CODE_RABBIT, 1)]),
            ..ReviewerView::default()
        };

        assert_eq!(
            reviewer_statuses(&view, "pr", now()),
            vec![json!({"name":"Copilot","state":"comments","url":"pr","detail":"2"})]
        );
    }

    #[test]
    fn threads_are_told_apart_by_login_and_account_type() {
        let item = |login: &str, kind: Option<&str>, resolved: bool| Thread {
            resolved,
            opener: Author {
                login: Some(login.to_owned()),
                kind: kind.map(str::to_owned),
            },
        };
        let counts = count_threads(&[
            item("alice", None, false),
            item("Copilot-pull-request-reviewer", None, false),
            item("coderabbitai", Some("Bot"), false),
            item("renovate[bot]", None, false),
            item("alice", None, true),
            item("", None, false),
        ]);

        assert_eq!(
            counts,
            Threads {
                unresolved: Unresolved::from_iter([(Bot::COPILOT, 1), (Bot::CODE_RABBIT, 1)]),
                human: 1,
                bot: 3
            }
        );
    }
}
