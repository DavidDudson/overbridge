use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use ob_cli::{Env, Git};
use ob_prlist::{Ask, BotRepo, Bots, Requester, Verdict};
use ob_proto::state_view::{StateError, Workspaces};
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::pr_act::{Gh, GhProc};
use crate::pr_target::{Refusal, Target, parse_flags, resolve};
use crate::{Exit, Io, Server};

const LIMIT: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize)]
struct Report {
    ok: bool,
    pr: u64,
    #[serde(flatten)]
    verdicts: Verdicts,
}

/// Each bot's verdict by [`ob_prlist::ReviewBot::id`], in the order the report prints them.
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

/// A bot with what the target's checkout says about it.
#[derive(Debug, Clone, Copy)]
struct Asker {
    id: &'static str,
    requester: Requester,
    repo: BotRepo,
}

/// What is read of the target before `gh` runs.
#[derive(Debug)]
struct Setup {
    askers: Vec<Asker>,
    config: Option<Value>,
    comment_refusal: Option<&'static str>,
}

fn askers(bots: Bots, dir: &Path) -> Result<Vec<Asker>, String> {
    bots.all()
        .filter_map(|bot| bot.requester.map(|requester| (bot.id, requester)))
        .map(|(id, requester)| {
            (requester.repo)(dir)
                .map(|repo| Asker {
                    id,
                    requester,
                    repo,
                })
                .map_err(|fault| fault.to_string())
        })
        .collect()
}

fn report(gh: &dyn Gh, target: &Target, setup: &Setup, now: Timestamp) -> Result<Report, String> {
    let pr = target.pr.to_string();
    let reply = gh.call(&[
        "pr",
        "view",
        &pr,
        "-R",
        &target.slug,
        "--json",
        "isDraft,headRefOid,comments,reviews,reviewRequests",
    ]);

    if reply.code != 0 {
        return Err(format!("PR #{pr} not read: {}", reply.why_failed()));
    }
    let view: Value = serde_json::from_str(&reply.stdout)
        .map_err(|fault| format!("PR #{pr} not read: {fault}"))?;
    let ask = Ask {
        gh,
        slug: &target.slug,
        pr: target.pr,
        view: &view,
        config: setup.config.as_ref(),
        comment_refusal: setup.comment_refusal,
        now,
    };

    Ok(Report {
        ok: true,
        pr: target.pr,
        verdicts: Verdicts(
            setup
                .askers
                .iter()
                .map(|asker| (asker.id, (asker.requester.request)(&ask, asker.repo)))
                .collect(),
        ),
    })
}

fn config_of(env: &Env, target: &Target) -> Option<Value> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary).ok()?;
    let repo = ob_cli::env::repo_of(&env.root, &target.dir);

    ob_config::load_config_file(
        &target.dir.join("overbridge.yml"),
        repo.as_deref(),
        &layers,
        target.slug.split('/').next(),
    )
    .ok()
}

fn setup_of(env: &Env, bots: Bots, target: &Target) -> Result<Setup, String> {
    Ok(Setup {
        askers: askers(bots, &target.dir)?,
        config: config_of(env, target),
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

fn answer(
    env: &Env,
    bots: Bots,
    git: &dyn Git,
    args: &[&str],
    now: Timestamp,
) -> Result<Report, String> {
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
    let setup = setup_of(env, bots, &target)?;
    let gh = GhProc {
        cwd: &target.dir,
        limit: LIMIT,
    };

    report(&gh, &target, &setup, now)
}

pub(crate) fn run(
    (env, bots): (&Env, Bots),
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let done = answer(env, bots, git, args, Timestamp::now()).and_then(|report| {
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
