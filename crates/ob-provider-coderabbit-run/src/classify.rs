//! `CodeRabbit` is advisory: nothing may gate on these states. The matched strings are recorded in
//! `tests/fixtures/coderabbit.json`.

use std::sync::LazyLock;

use jiff::{SignedDuration, Timestamp};
use ob_prlist::{BotCheck, BotComment, BotReview, BotSignals, BotState};
use regex::Regex;

pub(crate) const RATE_LIMIT_MARKER: &str = "rate limited by coderabbit.ai";
const FAILURE_MARKER: &str = "failure by coderabbit.ai";
/// `CodeRabbit`'s pause notice; its status check title is `Review paused`.
const PAUSED_WORDS: [&str; 2] = ["review paused", "reviews paused"];

/// A started check pending longer than this reads as absent.
pub(crate) const DEFAULT_PENDING: SignedDuration = SignedDuration::from_secs(300);

fn at(text: &str) -> Option<Timestamp> {
    text.parse::<Timestamp>().ok()
}

fn newer(left: &str, right: &str) -> bool {
    match (at(left), at(right)) {
        (Some(first), Some(second)) => first > second,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

fn latest_with<'text>(
    comments: &'text [BotComment<'text>],
    needle: &str,
) -> Option<&'text BotComment<'text>> {
    comments
        .iter()
        .rfind(|comment| comment.body.to_ascii_lowercase().contains(needle))
}

fn limit_wait(body: &str) -> Option<String> {
    static WAIT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)available in\s+([^*\n.]+?)\.?\s*\*\*").ok());
    let caps = WAIT.as_ref()?.captures(body)?;
    let wait = caps.get(1)?.as_str().trim();
    (!wait.is_empty()).then(|| wait.to_owned())
}

fn after_review(comment: &BotComment<'_>, latest_review: Option<&BotReview<'_>>) -> bool {
    latest_review.is_none_or(|review| {
        review.submitted_at.is_empty() || newer(comment.created_at, review.submitted_at)
    })
}

fn from_check(check: &BotCheck<'_>, now: Timestamp, pending_for: SignedDuration) -> BotState {
    let outcome = [check.conclusion, check.state, check.status]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("");
    match outcome {
        "SUCCESS" | "PASSED" => BotState::Reviewed {
            changes_requested: false,
        },
        "NEUTRAL" | "SKIPPED" => BotState::Skipped,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" => BotState::Failed,
        _ => match at(check.started_at) {
            Some(started) if now.duration_since(started) > pending_for => BotState::Absent,
            _ => BotState::Pending,
        },
    }
}

/// A check still running after `pending_for` reads as [`BotState::Absent`].
pub(crate) fn classify(
    signals: &BotSignals<'_>,
    now: Timestamp,
    pending_for: SignedDuration,
) -> BotState {
    let review = signals.reviews.last();
    let notice = |needle: &str| {
        latest_with(signals.comments, needle).filter(|comment| after_review(comment, review))
    };
    if let Some(limit) = notice(RATE_LIMIT_MARKER) {
        return BotState::RateLimited {
            wait: limit_wait(limit.body),
        };
    }
    if let Some(done) = review {
        return BotState::Reviewed {
            changes_requested: done.changes_requested,
        };
    }
    if notice(FAILURE_MARKER).is_some() {
        return BotState::Failed;
    }
    if PAUSED_WORDS
        .into_iter()
        .any(|words| notice(words).is_some())
    {
        return BotState::Paused;
    }
    signals.check.as_ref().map_or(BotState::Absent, |check| {
        from_check(check, now, pending_for)
    })
}

/// `56 minutes` to `56m`, `1 hour 2 minutes` to `1h 2m`.
pub(crate) fn short_duration(text: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    const FIXTURE: &str = include_str!("../tests/fixtures/coderabbit.json");

    fn text(node: &Value, key: &str) -> String {
        node.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    fn want(node: &Value) -> BotState {
        let changes = node.get("changesRequested").and_then(Value::as_bool) == Some(true);
        match text(node, "state").as_str() {
            "RateLimited" => BotState::RateLimited {
                wait: node.get("wait").and_then(Value::as_str).map(str::to_owned),
            },
            "Reviewed" => BotState::Reviewed {
                changes_requested: changes,
            },
            "Pending" => BotState::Pending,
            "Skipped" => BotState::Skipped,
            "Paused" => BotState::Paused,
            "Failed" => BotState::Failed,
            _ => BotState::Absent,
        }
    }

    #[test]
    fn classifies_every_recorded_case() {
        let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
        let now = text(&fixture, "now").parse::<Timestamp>().unwrap();
        let window = SignedDuration::from_secs(fixture["pendingSeconds"].as_i64().unwrap());
        for case in fixture["cases"].as_array().unwrap() {
            let comments: Vec<(String, String)> = case["comments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|node| (text(node, "body"), text(node, "createdAt")))
                .collect();
            let comment_refs: Vec<BotComment<'_>> = comments
                .iter()
                .map(|(body, created_at)| BotComment { body, created_at })
                .collect();
            let reviews: Vec<(bool, String)> = case["reviews"]
                .as_array()
                .unwrap()
                .iter()
                .map(|node| {
                    (
                        node["changesRequested"].as_bool().unwrap(),
                        text(node, "submittedAt"),
                    )
                })
                .collect();
            let review_refs: Vec<BotReview<'_>> = reviews
                .iter()
                .map(|(changes_requested, submitted_at)| BotReview {
                    changes_requested: *changes_requested,
                    submitted_at,
                })
                .collect();
            let check_text = case["check"].as_object().map(|_| {
                [
                    text(&case["check"], "status"),
                    text(&case["check"], "conclusion"),
                    text(&case["check"], "state"),
                    text(&case["check"], "startedAt"),
                ]
            });
            let check = check_text.as_ref().map(|fields| BotCheck {
                status: &fields[0],
                conclusion: &fields[1],
                state: &fields[2],
                started_at: &fields[3],
            });
            let signals = BotSignals {
                comments: &comment_refs,
                reviews: &review_refs,
                check,
            };
            assert_eq!(
                classify(&signals, now, window),
                want(&case["want"]),
                "{}",
                text(case, "name")
            );
        }
    }

    #[test]
    fn shortens_durations() {
        for (text, want) in [
            ("56 minutes", "56m"),
            ("1 hour and 2 minutes", "1h 2m"),
            ("2 days 3 hours", "2d 3h"),
            (" 30 seconds ", "30s"),
            ("1 Hour AND 1 Minute", "1h 1m"),
            ("1 hour, 2 minutes", "1h, 2m"),
        ] {
            assert_eq!(short_duration(text), want, "{text}");
        }
    }
}
