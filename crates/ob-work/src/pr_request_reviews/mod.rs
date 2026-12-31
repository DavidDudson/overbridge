use std::path::Path;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use ob_cli::{Env, Git};
use ob_prlist::{
    Bot, CodeRabbitState, DEFAULT_PENDING, RabbitCheck, RabbitComment, RabbitReview, RabbitSignals,
    classify,
};
use ob_proto::state_view::{StateError, Workspaces};
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::pr_act::{Gh, GhProc, Reply};
use crate::pr_target::{Refusal, Target, parse_flags, resolve};
use crate::{Exit, Io, Server};

const LIMIT: Duration = Duration::from_secs(60);
const COPILOT_BOT: &str = "copilot-pull-request-reviewer[bot]";
const ASK: &str = "@coderabbitai review";

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Verdict {
    requested: bool,
    why: String,
}

#[derive(Debug, Serialize)]
struct Report {
    ok: bool,
    pr: u64,
    #[serde(flatten)]
    verdicts: Verdicts,
}

/// Each bot's verdict by [`Bot::id`], in the order the report prints them.
#[derive(Debug)]
struct Verdicts(Vec<(&'static str, Verdict)>);

impl Serialize for Verdicts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(id, verdict)| (id, verdict)))
    }
}

impl Report {
    fn any_requested(&self) -> bool {
        self.verdicts.0.iter().any(|(_, verdict)| verdict.requested)
    }
}

fn asked(why: impl Into<String>) -> Verdict {
    Verdict {
        requested: true,
        why: why.into(),
    }
}

fn skipped(why: impl Into<String>) -> Verdict {
    Verdict {
        requested: false,
        why: why.into(),
    }
}

#[derive(Debug, Clone, Copy)]
struct Repo {
    configured: bool,
    drafts: bool,
    pending: SignedDuration,
    comment_refusal: Option<&'static str>,
}

fn call(gh: &dyn Gh, args: &[&str]) -> Reply {
    gh.run(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
}

fn why_failed(reply: &Reply) -> String {
    [&reply.stderr, &reply.stdout]
        .into_iter()
        .find_map(|text| text.lines().next())
        .map_or_else(|| format!("exit {}", reply.code), str::to_owned)
}

fn text<'a>(node: &'a Value, pointer: &str) -> &'a str {
    node.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    node.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn by(node: &Value, bot: Bot) -> bool {
    bot.matches(text(node, "/author/login"))
}

/// When each review was asked of Copilot; `None` for a time that does not parse.
fn copilot_requests(gh: &dyn Gh, target: &Target) -> Result<Vec<Option<Timestamp>>, String> {
    let path = format!("repos/{}/issues/{}/timeline", target.slug, target.pr);
    let reply = call(
        gh,
        &[
            "api",
            "--paginate",
            &path,
            "--jq",
            ".[] | select(.event == \"review_requested\") | \"\\(.requested_reviewer.login) \\(.created_at)\"",
        ],
    );

    if reply.code != 0 {
        return Err(why_failed(&reply));
    }

    Ok(reply
        .stdout
        .lines()
        .filter(|line| Bot::COPILOT.matches(line))
        .map(|line| {
            line.split_whitespace()
                .last()
                .and_then(|at| at.parse().ok())
        })
        .collect())
}

fn head_time(gh: &dyn Gh, target: &Target, head: &str) -> Result<Timestamp, String> {
    let path = format!("repos/{}/commits/{head}", target.slug);
    let reply = call(gh, &["api", &path, "--jq", ".commit.committer.date"]);

    if reply.code != 0 {
        return Err(why_failed(&reply));
    }

    reply
        .stdout
        .trim()
        .parse()
        .map_err(|fault| format!("{fault}"))
}

/// A review or a request that cannot be placed against the head counts as made for it.
fn copilot_seen(view: &Value) -> Option<&'static str> {
    let head = text(view, "/headRefOid");
    let reviewed = list(view, "reviews")
        .iter()
        .filter(|node| by(node, Bot::COPILOT))
        .map(|node| text(node, "/commit/oid"))
        .any(|oid| oid.is_empty() || head.is_empty() || oid == head);

    if reviewed {
        return Some("already reviewed");
    }
    let waiting = list(view, "reviewRequests")
        .iter()
        .any(|node| Bot::COPILOT.matches(text(node, "/login")));

    waiting.then_some("already requested")
}

fn refused_copilot(reply: &Reply) -> Verdict {
    let said = format!("{} {}", reply.stdout, reply.stderr);

    if said.contains("404") || said.contains("may only be requested from collaborators") {
        return skipped("Copilot review is not enabled for this repo");
    }

    skipped(format!("request failed: {}", why_failed(reply)))
}

fn post_copilot(gh: &dyn Gh, target: &Target, before: usize) -> Verdict {
    let path = format!(
        "repos/{}/pulls/{}/requested_reviewers",
        target.slug, target.pr
    );
    let field = format!("reviewers[]={COPILOT_BOT}");
    let reply = call(gh, &["api", "-X", "POST", &path, "-f", &field]);

    if reply.code != 0 {
        return refused_copilot(&reply);
    }
    match copilot_requests(gh, target) {
        Ok(after) if after.len() <= before => {
            asked("requested, but the timeline shows no request: the quota may be spent")
        }
        _ => asked("requested"),
    }
}

fn asked_for_head(
    gh: &dyn Gh,
    target: &Target,
    view: &Value,
    requests: &[Option<Timestamp>],
) -> Result<bool, String> {
    let answered = list(view, "reviews")
        .iter()
        .filter(|node| by(node, Bot::COPILOT))
        .filter_map(|node| text(node, "/submittedAt").parse::<Timestamp>().ok())
        .max();
    let head = text(view, "/headRefOid");

    if requests.is_empty() || head.is_empty() {
        return Ok(!requests.is_empty());
    }
    let pushed = head_time(gh, target, head)?;

    Ok(requests
        .iter()
        .any(|at| at.is_none_or(|at| at >= pushed && answered.is_none_or(|done| at > done))))
}

fn copilot(gh: &dyn Gh, target: &Target, view: &Value) -> Verdict {
    if let Some(why) = copilot_seen(view) {
        return skipped(why);
    }
    let requests = match copilot_requests(gh, target) {
        Ok(requests) => requests,
        Err(why) => return skipped(format!("timeline not read, so not requested: {why}")),
    };

    match asked_for_head(gh, target, view, &requests) {
        Ok(true) => skipped("already requested"),
        Ok(false) => post_copilot(gh, target, requests.len()),
        Err(why) => skipped(format!("head commit not read, so not requested: {why}")),
    }
}

fn comments(view: &Value) -> Vec<(&str, &str)> {
    let mut found: Vec<(&str, &str)> = list(view, "comments")
        .iter()
        .filter(|node| by(node, Bot::CODE_RABBIT))
        .map(|node| (text(node, "/body"), text(node, "/createdAt")))
        .collect();

    found.sort_by_key(|(_, at)| *at);
    found
}

fn rabbit_check(checks: &[Value]) -> Option<&Value> {
    checks
        .iter()
        .find(|node| Bot::CODE_RABBIT.matches(text(node, "/name")))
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
            reviewed: list(view, "reviews")
                .iter()
                .any(|node| by(node, Bot::CODE_RABBIT)),
            check: rabbit_check(checks),
        }
    }

    const fn present(&self) -> bool {
        self.reviewed || self.check.is_some() || !self.comments.is_empty()
    }

    fn description(&self) -> String {
        self.check
            .map_or_default(|node| text(node, "/description").to_ascii_lowercase())
    }

    fn state(&self, now: Timestamp, pending: SignedDuration) -> CodeRabbitState {
        let rows: Vec<RabbitComment<'_>> = self
            .comments
            .iter()
            .map(|&(body, created_at)| RabbitComment { body, created_at })
            .collect();
        let reviews: Vec<RabbitReview<'_>> = Vec::new();
        let check = self.check.map(|node| RabbitCheck {
            status: "",
            conclusion: "",
            state: text(node, "/state"),
            started_at: text(node, "/startedAt"),
        });

        classify(
            &RabbitSignals {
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

fn blocked(signals: &Signals<'_>, now: Timestamp, pending: SignedDuration) -> Option<&'static str> {
    let described = signals.description();

    if described.contains("rate limit") {
        return Some("out of quota");
    }
    if described.contains("paused") {
        return Some("reviews are paused");
    }
    match signals.state(now, pending) {
        CodeRabbitState::RateLimited { .. } => Some("out of quota"),
        CodeRabbitState::Paused => Some("reviews are paused"),
        CodeRabbitState::Failed => Some("the review failed"),
        CodeRabbitState::Pending => Some("its check is still running"),
        CodeRabbitState::Reviewed { .. } if !described.contains("skipped") => {
            Some("already reviewed")
        }
        CodeRabbitState::Reviewed { .. } | CodeRabbitState::Skipped | CodeRabbitState::Absent => {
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
        .any(|node| !by(node, Bot::CODE_RABBIT) && text(node, "/body").contains(ASK));

    asked.then_some("already requested")
}

fn ineligible(view: &Value, repo: Repo, signals: &Signals<'_>) -> Option<&'static str> {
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

fn coderabbit(gh: &dyn Gh, target: &Target, view: &Value, repo: Repo, now: Timestamp) -> Verdict {
    let pr = target.pr.to_string();
    let found = call(
        gh,
        &[
            "pr",
            "checks",
            &pr,
            "-R",
            &target.slug,
            "--json",
            "name,state,description,startedAt",
        ],
    );
    let checks: Vec<Value> = serde_json::from_str(&found.stdout).unwrap_or_default();
    let signals = Signals::of(view, &checks);

    if let Some(why) = ineligible(view, repo, &signals)
        .or_else(|| blocked(&signals, now, repo.pending))
        .or(repo.comment_refusal)
    {
        return skipped(why);
    }
    let reply = call(
        gh,
        &["pr", "comment", &pr, "-R", &target.slug, "--body", ASK],
    );

    if reply.code == 0 {
        asked("commented on the draft")
    } else {
        skipped(format!("comment failed: {}", why_failed(&reply)))
    }
}

fn report(gh: &dyn Gh, target: &Target, repo: Repo, now: Timestamp) -> Result<Report, String> {
    let pr = target.pr.to_string();
    let reply = call(
        gh,
        &[
            "pr",
            "view",
            &pr,
            "-R",
            &target.slug,
            "--json",
            "isDraft,headRefOid,comments,reviews,reviewRequests",
        ],
    );

    if reply.code != 0 {
        return Err(format!("PR #{pr} not read: {}", why_failed(&reply)));
    }
    let view: Value = serde_json::from_str(&reply.stdout)
        .map_err(|fault| format!("PR #{pr} not read: {fault}"))?;

    Ok(Report {
        ok: true,
        pr: target.pr,
        verdicts: Verdicts(vec![
            (Bot::COPILOT.id, copilot(gh, target, &view)),
            (
                Bot::CODE_RABBIT.id,
                coderabbit(gh, target, &view, repo, now),
            ),
        ]),
    })
}

fn drafts_reviewed(dir: &Path) -> Result<Option<bool>, String> {
    for name in [".coderabbit.yaml", ".coderabbit.yml"] {
        let file = dir.join(name);
        let Ok(body) = std::fs::read_to_string(&file) else {
            continue;
        };
        let parsed = ob_cli::parse_yaml(&body, &file.display().to_string())
            .map_err(|fault| fault.to_string())?;
        let drafts = parsed
            .pointer("/reviews/auto_review/drafts")
            .and_then(Value::as_bool);

        return Ok(Some(drafts == Some(true)));
    }

    Ok(None)
}

fn pending_of(env: &Env, target: &Target) -> Option<SignedDuration> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml")).ok()?;
    let repo = ob_cli::env::repo_of(&env.root, &target.dir);
    let config = ob_config::load_config_file(
        &target.dir.join("overbridge.yml"),
        repo.as_deref(),
        &layers,
        target.slug.split('/').next(),
    )
    .ok()?;
    let seconds = config
        .pointer("/review/coderabbit/pending-seconds")
        .and_then(Value::as_i64)?;

    Some(SignedDuration::from_secs(seconds))
}

fn repo_of_target(env: &Env, target: &Target) -> Result<Repo, String> {
    let drafts = drafts_reviewed(&target.dir)?;

    Ok(Repo {
        configured: drafts.is_some(),
        drafts: drafts == Some(true),
        pending: pending_of(env, target).unwrap_or(DEFAULT_PENDING),
        comment_refusal: crate::audited::comment_refusal(env, ob_proc::under_agent()),
    })
}

const REVIEW_REFUSAL: &str =
    "this is a review environment. Do not post anything on GitHub. The user posts the feedback";

/// Whether `ws` is a review workspace. With no state file it counts as one.
fn held_for_review(meta: &Path, ws: &str) -> Result<bool, StateError> {
    let Some(state) = crate::state::load(meta)? else {
        return Ok(true);
    };

    Ok(Workspaces::of(&state)?.record(ws)?.is_some_and(|record| {
        record
            .fields()
            .get("review")
            .is_some_and(|review| !review.is_null())
    }))
}

fn answer(env: &Env, git: &dyn Git, args: &[&str], now: Timestamp) -> Result<Report, String> {
    let flags = parse_flags(args, &[]).map_err(|Refusal(message)| message)?;
    for ws in [env.name.as_deref(), flags.ws.as_deref()]
        .into_iter()
        .flatten()
    {
        if held_for_review(&env.meta(), ws).map_err(|why| why.to_string())? {
            return Err(REVIEW_REFUSAL.to_owned());
        }
    }
    let target = resolve(env, git, &flags).map_err(|Refusal(message)| message)?;
    let repo = repo_of_target(env, &target)?;
    let gh = GhProc {
        cwd: &target.dir,
        limit: LIMIT,
    };

    report(&gh, &target, repo, now)
}

pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let done = answer(env, git, args, Timestamp::now()).and_then(|report| {
        if report.any_requested() {
            let ws = env.name.as_deref().unwrap_or_default();
            let path = format!("/gh/invalidate?ws={ws}&numbers={}", report.pr);

            drop(server.post(&path, ""));
        }
        serde_json::to_string(&report).map_err(|fault| fault.to_string())
    });
    let written = match &done {
        Ok(line) => writeln!(io.out, "{line}"),
        Err(why) => writeln!(io.err, "overbridge: {why}"),
    };

    Exit::Code(i32::from(done.is_err() || written.is_err()))
}

#[cfg(test)]
mod tests;
