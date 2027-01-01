//! Asking `CodeRabbit` for a review of a draft, by comment.

use std::path::Path;

use jiff::{SignedDuration, Timestamp};
use ob_prlist::{
    Ask, BotCheck, BotComment, BotRepo, BotReview, BotSignals, BotState, Classifier, RepoError,
    Requester, Verdict, list, text,
};
use serde_json::Value;

use crate::BOT;

const ASK: &str = "@coderabbitai review";

pub(crate) const REQUESTER: Requester = Requester { repo, request };

fn repo(dir: &Path) -> Result<BotRepo, RepoError> {
    for name in [".coderabbit.yaml", ".coderabbit.yml"] {
        let file = dir.join(name);
        let Ok(body) = std::fs::read_to_string(&file) else {
            continue;
        };
        let parsed = ob_config::parse_yaml(&body, &file.display().to_string())
            .map_err(|err| RepoError::settings(&file, err))?;
        let drafts = parsed
            .pointer("/reviews/auto_review/drafts")
            .and_then(Value::as_bool);

        return Ok(BotRepo {
            configured: true,
            drafts: drafts == Some(true),
        });
    }

    Ok(BotRepo::default())
}

fn comments(view: &Value) -> Vec<(&str, &str)> {
    let mut found: Vec<(&str, &str)> = list(view, "comments")
        .iter()
        .filter(|node| BOT.wrote(node))
        .map(|node| (text(node, "/body"), text(node, "/createdAt")))
        .collect();

    found.sort_by_key(|(_, at)| *at);
    found
}

struct Signals<'a> {
    comments: Vec<(&'a str, &'a str)>,
    reviewed: bool,
    check: Option<&'a Value>,
}

impl<'a> Signals<'a> {
    fn of(view: &'a Value, checks: &'a [Value]) -> Self {
        Self {
            comments: comments(view),
            reviewed: list(view, "reviews").iter().any(|node| BOT.wrote(node)),
            check: checks.iter().find(|node| BOT.matches(text(node, "/name"))),
        }
    }

    const fn present(&self) -> bool {
        self.reviewed || self.check.is_some() || !self.comments.is_empty()
    }

    fn description(&self) -> String {
        self.check
            .map_or_default(|node| text(node, "/description").to_ascii_lowercase())
    }

    fn state(&self, classifier: Classifier, now: Timestamp, pending: SignedDuration) -> BotState {
        let rows: Vec<BotComment<'_>> = self
            .comments
            .iter()
            .map(|&(body, created_at)| BotComment { body, created_at })
            .collect();
        let reviews: Vec<BotReview<'_>> = Vec::new();
        let check = self.check.map(|node| BotCheck {
            status: "",
            conclusion: "",
            state: text(node, "/state"),
            started_at: text(node, "/startedAt"),
        });

        (classifier.classify)(
            &BotSignals {
                comments: &rows,
                reviews: &reviews,
                check,
            },
            now,
            pending,
        )
    }

    fn skip_notice(&self) -> bool {
        self.comments.iter().any(|(body, _)| {
            let body = body.to_ascii_lowercase();

            body.contains("review skipped") && !body.contains("draft")
        })
    }
}

/// The configured `pending-seconds` overrides the classifier's own wait.
fn blocked(signals: &Signals<'_>, ask: &Ask<'_>) -> Option<&'static str> {
    let described = signals.description();

    if described.contains("rate limit") {
        return Some("out of quota");
    }
    if described.contains("paused") {
        return Some("reviews are paused");
    }
    let classifier = BOT.classifier?;
    let pending = ask
        .config
        .and_then(|config| config.pointer("/review/coderabbit/pending-seconds"))
        .and_then(Value::as_i64)
        .map_or(classifier.pending, SignedDuration::from_secs);

    match signals.state(classifier, ask.now, pending) {
        BotState::RateLimited { .. } => Some("out of quota"),
        BotState::Paused => Some("reviews are paused"),
        BotState::Failed => Some("the review failed"),
        BotState::Pending => Some("its check is still running"),
        BotState::Reviewed { .. } if !described.contains("skipped") => Some("already reviewed"),
        BotState::Reviewed { .. } | BotState::Skipped | BotState::Absent => {
            signals.skip_notice().then_some("it skipped the review")
        }
    }
}

fn already(view: &Value, signals: &Signals<'_>) -> Option<&'static str> {
    if signals.reviewed {
        return Some("already reviewed");
    }
    let asked = list(view, "comments")
        .iter()
        .any(|node| !BOT.wrote(node) && text(node, "/body").contains(ASK));

    asked.then_some("already requested")
}

fn ineligible(view: &Value, repo: BotRepo, signals: &Signals<'_>) -> Option<&'static str> {
    if !repo.configured && !signals.present() {
        return Some("the repo shows no CodeRabbit config, comment or check");
    }
    if let Some(why) = already(view, signals) {
        return Some(why);
    }
    if view.get("isDraft").and_then(Value::as_bool) != Some(true) {
        return Some("a ready PR is reviewed without asking");
    }

    repo.drafts
        .then_some("its config reviews drafts without asking")
}

fn request(ask: &Ask<'_>, repo: BotRepo) -> Verdict {
    let pr = ask.pr.to_string();
    let found = ask.gh.call(&[
        "pr",
        "checks",
        &pr,
        "-R",
        ask.slug,
        "--json",
        "name,state,description,startedAt",
    ]);
    let checks: Vec<Value> = serde_json::from_str(&found.stdout).unwrap_or_default();
    let signals = Signals::of(ask.view, &checks);

    if let Some(why) = ineligible(ask.view, repo, &signals)
        .or_else(|| blocked(&signals, ask))
        .or(ask.comment_refusal)
    {
        return Verdict::skipped(why);
    }
    let reply = ask
        .gh
        .call(&["pr", "comment", &pr, "-R", ask.slug, "--body", ASK]);

    if reply.code == 0 {
        Verdict::asked("commented on the draft")
    } else {
        Verdict::skipped(format!("comment failed: {}", reply.why_failed()))
    }
}

#[cfg(test)]
mod tests;
