//! Automated reviewers on a PR: who is a bot, each reviewer's status and the unresolved threads. The binaries'
//! roots say which bots there are ([`Bots`]). Login matching ignores ASCII case only.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::request::{Requester, text};
use crate::signals::Classifier;

/// Reads one bot's status off a PR; `None` when the bot never showed up.
pub type Status = fn(&ReviewerView, &str, Timestamp) -> Option<Map<String, Value>>;

/// A reviewer with a status of its own: one entry of [`Bots`].
#[derive(Debug, Clone, Copy)]
pub struct ReviewBot {
    /// Keys [`Unresolved`] and the request report; a login or check name that holds it is this reviewer's.
    pub id: &'static str,
    /// The name rows, served counts and stored state carry.
    pub name: &'static str,
    /// Its running review is never waited for, and its checks never decide CI.
    pub advisory: bool,
    /// Reads this bot's status off a PR.
    pub status: Status,
    /// Reads its signals into a state, for a bot that is asked by comment.
    pub classifier: Option<Classifier>,
    /// How it is asked for a review.
    pub requester: Option<Requester>,
}

impl ReviewBot {
    /// Whether a login or check name is this reviewer's.
    #[must_use]
    pub fn matches(self, text: &str) -> bool {
        text.to_ascii_lowercase().contains(self.id)
    }

    /// Whether this reviewer wrote a review or comment node of `gh pr view`.
    #[must_use]
    pub fn wrote(self, node: &Value) -> bool {
        self.matches(text(node, "/author/login"))
    }

    /// The status row [`Status`] answers with.
    #[must_use]
    pub fn row(self, state: &str, url: &str, detail: Option<String>) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("name".into(), self.name.into());
        map.insert("state".into(), state.into());
        map.insert("url".into(), url.into());
        if let Some(found) = detail {
            map.insert("detail".into(), found.into());
        }
        map
    }
}

/// Every bot a binary links, in the order rows and counts list them.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bots(pub &'static [ReviewBot]);

impl Bots {
    /// The bots, in order.
    pub fn all(self) -> impl Iterator<Item = ReviewBot> {
        self.0.iter().copied()
    }

    /// The reviewer a login belongs to.
    #[must_use]
    pub fn of(self, login: &str) -> Option<ReviewBot> {
        self.all().find(|bot| bot.matches(login))
    }

    /// The reviewer a row's `name` names.
    #[must_use]
    pub fn named(self, name: &str) -> Option<ReviewBot> {
        self.all().find(|bot| bot.name == name)
    }

    /// The reviewer with this [`ReviewBot::id`].
    #[must_use]
    pub fn by_id(self, id: &str) -> Option<ReviewBot> {
        self.all().find(|bot| bot.id == id)
    }

    /// Whether a check, status or login is an advisory bot's.
    #[must_use]
    pub fn is_advisory(self, name: &str) -> bool {
        self.all().any(|bot| bot.advisory && bot.matches(name))
    }

    /// Whether a thread author is automated, by account type or by login.
    fn is_bot(self, login: &str, kind: Option<&str>) -> bool {
        let lower = login.to_ascii_lowercase();
        !login.is_empty()
            && (kind == Some("Bot")
                || self.of(login).is_some()
                || lower.ends_with("[bot]")
                || lower.ends_with("-bot")
                || lower == "github-actions")
    }

    /// Counts the unresolved threads: a thread belongs to whoever opened it.
    #[must_use]
    pub fn count_threads(self, threads: &[Thread]) -> Threads {
        threads.iter().filter(|thread| !thread.resolved).fold(
            Threads::default(),
            |mut out, thread| {
                let login = thread.opener.login_text();
                if let Some(bot) = self.of(login) {
                    let count = out.unresolved.0.entry(bot.id).or_default();
                    *count = count.saturating_add(1);
                }
                if self.is_bot(login, thread.opener.kind.as_deref()) {
                    out.bot = out.bot.saturating_add(1);
                } else if !login.is_empty() {
                    out.human = out.human.saturating_add(1);
                }
                out
            },
        )
    }

    /// Each bot's status for the PR at `pr` (its URL), judged at `now`. A bot that never showed up is left out.
    #[must_use]
    pub fn statuses(self, view: &ReviewerView, pr: &str, now: Timestamp) -> Vec<Value> {
        self.all()
            .filter_map(|bot| {
                (bot.status)(view, pr, now).map(|row| flag(row, view.unresolved.of(bot)))
            })
            .collect()
    }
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

impl Review {
    /// The state word a status row gives a landed review.
    #[must_use]
    pub fn verdict(&self) -> &'static str {
        if self.state.as_deref() == Some("CHANGES_REQUESTED") {
            "changes"
        } else {
            "reviewed"
        }
    }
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

/// Unresolved review threads each automated reviewer opened, by [`ReviewBot::id`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unresolved(BTreeMap<&'static str, u64>);

impl Unresolved {
    /// How many `bot` opened.
    #[must_use]
    pub fn of(&self, bot: ReviewBot) -> u64 {
        self.0.get(bot.id).copied().unwrap_or(0)
    }
}

impl FromIterator<(ReviewBot, u64)> for Unresolved {
    fn from_iter<I: IntoIterator<Item = (ReviewBot, u64)>>(counts: I) -> Self {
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

/// Unresolved threads beat every other state: they are what needs doing next.
fn flag(mut map: Map<String, Value>, unresolved: u64) -> Value {
    if unresolved > 0 {
        map.insert("state".into(), "comments".into());
        map.insert("detail".into(), unresolved.to_string().into());
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn silent(_: &ReviewerView, _: &str, _: Timestamp) -> Option<Map<String, Value>> {
        None
    }

    #[expect(clippy::unnecessary_wraps, reason = "the port's status signature")]
    fn always(_: &ReviewerView, pr: &str, _: Timestamp) -> Option<Map<String, Value>> {
        Some(ALWAYS.row("none", pr, None))
    }

    const ALWAYS: ReviewBot = ReviewBot {
        id: "always",
        name: "Always",
        advisory: false,
        status: always,
        classifier: None,
        requester: None,
    };
    const QUIET: ReviewBot = ReviewBot {
        id: "quiet",
        name: "Quiet",
        advisory: true,
        status: silent,
        classifier: None,
        requester: None,
    };
    const BOTS: Bots = Bots(&[ALWAYS, QUIET]);

    #[test]
    fn open_threads_beat_every_other_state_and_a_silent_bot_is_left_out() {
        let view = ReviewerView {
            unresolved: Unresolved::from_iter([(ALWAYS, 2), (QUIET, 1)]),
            ..ReviewerView::default()
        };

        assert_eq!(
            BOTS.statuses(&view, "pr", Timestamp::UNIX_EPOCH),
            vec![json!({"name":"Always","state":"comments","url":"pr","detail":"2"})]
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
        let counts = BOTS.count_threads(&[
            item("alice", None, false),
            item("Always-pull-request-reviewer", None, false),
            item("quietai", Some("Bot"), false),
            item("renovate[bot]", None, false),
            item("alice", None, true),
            item("", None, false),
        ]);

        assert_eq!(
            counts,
            Threads {
                unresolved: Unresolved::from_iter([(ALWAYS, 1), (QUIET, 1)]),
                human: 1,
                bot: 3
            }
        );
    }
}
