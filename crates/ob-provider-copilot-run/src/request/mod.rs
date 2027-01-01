//! Asking Copilot for a review, once per head commit.

use jiff::Timestamp;
use ob_prlist::{Ask, BotRepo, GhReply, Requester, Verdict, list, text};

use crate::BOT;

const LOGIN: &str = "copilot-pull-request-reviewer[bot]";

pub(crate) const REQUESTER: Requester = Requester {
    repo: |_| Ok(BotRepo::default()),
    request,
};

/// When each review was asked of Copilot; `None` for a time that does not parse.
fn requests(ask: &Ask<'_>) -> Result<Vec<Option<Timestamp>>, String> {
    let path = format!("repos/{}/issues/{}/timeline", ask.slug, ask.pr);
    let reply = ask.gh.call(&[
        "api",
        "--paginate",
        &path,
        "--jq",
        ".[] | select(.event == \"review_requested\") | \"\\(.requested_reviewer.login) \\(.created_at)\"",
    ]);

    if reply.code != 0 {
        return Err(reply.why_failed());
    }

    Ok(reply
        .stdout
        .lines()
        .filter(|line| BOT.matches(line))
        .map(|line| {
            line.split_whitespace()
                .last()
                .and_then(|at| at.parse().ok())
        })
        .collect())
}

fn head_time(ask: &Ask<'_>, head: &str) -> Result<Timestamp, String> {
    let path = format!("repos/{}/commits/{head}", ask.slug);
    let reply = ask
        .gh
        .call(&["api", &path, "--jq", ".commit.committer.date"]);

    if reply.code != 0 {
        return Err(reply.why_failed());
    }

    reply
        .stdout
        .trim()
        .parse()
        .map_err(|fault| format!("{fault}"))
}

/// A review or a request that cannot be placed against the head counts as made for it.
fn seen(ask: &Ask<'_>) -> Option<&'static str> {
    let head = text(ask.view, "/headRefOid");
    let reviewed = list(ask.view, "reviews")
        .iter()
        .filter(|node| BOT.wrote(node))
        .map(|node| text(node, "/commit/oid"))
        .any(|oid| oid.is_empty() || head.is_empty() || oid == head);

    if reviewed {
        return Some("already reviewed");
    }
    let waiting = list(ask.view, "reviewRequests")
        .iter()
        .any(|node| BOT.matches(text(node, "/login")));

    waiting.then_some("already requested")
}

fn refused(reply: &GhReply) -> Verdict {
    let said = format!("{} {}", reply.stdout, reply.stderr);

    if said.contains("404") || said.contains("may only be requested from collaborators") {
        return Verdict::skipped("Copilot review is not enabled for this repo");
    }

    Verdict::skipped(format!("request failed: {}", reply.why_failed()))
}

fn post(ask: &Ask<'_>, before: usize) -> Verdict {
    let path = format!("repos/{}/pulls/{}/requested_reviewers", ask.slug, ask.pr);
    let field = format!("reviewers[]={LOGIN}");
    let reply = ask.gh.call(&["api", "-X", "POST", &path, "-f", &field]);

    if reply.code != 0 {
        return refused(&reply);
    }
    match requests(ask) {
        Ok(after) if after.len() <= before => {
            Verdict::asked("requested, but the timeline shows no request: the quota may be spent")
        }
        _ => Verdict::asked("requested"),
    }
}

fn asked_for_head(ask: &Ask<'_>, requests: &[Option<Timestamp>]) -> Result<bool, String> {
    let answered = list(ask.view, "reviews")
        .iter()
        .filter(|node| BOT.wrote(node))
        .filter_map(|node| text(node, "/submittedAt").parse::<Timestamp>().ok())
        .max();
    let head = text(ask.view, "/headRefOid");

    if requests.is_empty() || head.is_empty() {
        return Ok(!requests.is_empty());
    }
    let pushed = head_time(ask, head)?;

    Ok(requests
        .iter()
        .any(|at| at.is_none_or(|at| at >= pushed && answered.is_none_or(|done| at > done))))
}

fn request(ask: &Ask<'_>, _repo: BotRepo) -> Verdict {
    if let Some(why) = seen(ask) {
        return Verdict::skipped(why);
    }
    let requests = match requests(ask) {
        Ok(requests) => requests,
        Err(why) => {
            return Verdict::skipped(format!("timeline not read, so not requested: {why}"));
        }
    };

    match asked_for_head(ask, &requests) {
        Ok(true) => Verdict::skipped("already requested"),
        Ok(false) => post(ask, requests.len()),
        Err(why) => Verdict::skipped(format!("head commit not read, so not requested: {why}")),
    }
}

#[cfg(test)]
mod tests;
