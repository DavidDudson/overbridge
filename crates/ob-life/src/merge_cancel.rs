use std::process::Command;

use ob_automation::Note;
use ob_checkq::run::stop_checks_for;
use ob_ids::GithubRepo;
use ob_proto::state::State;
use ob_stacks::{containing, local_stacks};
use ob_sweep::{superseded_runs, sweep_candidates};
use ob_time::parse_utc;
use serde_json::Value;

use crate::add::get_repo;
use crate::cleanup::root_limits;
use crate::icebox::kill_grace_ms;
use crate::opening::log;
use crate::order::pid_alive;
use crate::rm::claims_of;
use crate::rm_cache::{claimed_cache, held_top};
use crate::rm_types::Claim;
use crate::{Ctx, journal};

pub(crate) fn cancel_merged(
    ctx: &mut Ctx<'_>,
    state: &State,
    workspaces: &serde_json::Map<String, Value>,
) {
    for ws in sweep_candidates(state, ctx.now_ms, &|pid| pid_alive(pid)) {
        let Some(claims) = workspaces
            .get(&ws)
            .and_then(Value::as_object)
            .and_then(|record| claims_of(&ws, record).ok())
        else {
            continue;
        };
        let top = held_top(ctx.obd.map(|api| -> &dyn crate::SessionApi { api }), &ws);
        let cache = claimed_cache(top.unwrap_or_default(), &claims);
        let Some(merged) = cache.get("merged").filter(|found| found.is_object()) else {
            continue;
        };
        let marks = ctx.env.meta().join("merge-cancelled");
        let mark = marks.join(format!("{ws}.json"));
        let heads = merged.to_string();

        if std::fs::read_to_string(&mark).is_ok_and(|done| done == heads) || stacked(ctx, &claims) {
            continue;
        }
        let [claim] = claims.as_slice() else {
            continue;
        };
        let Some(head) = merged.get(&claim.repo).and_then(Value::as_str) else {
            continue;
        };
        let left = match left_running(ctx, claim, head) {
            Ok(Some(left)) => left,
            Ok(None) => continue,
            Err(fault) => {
                log(
                    ctx,
                    &format!("{ws}: not cancelling yet after the merge: {fault}"),
                );
                continue;
            }
        };
        if let Err(fault) =
            std::fs::create_dir_all(&marks).and_then(|()| std::fs::write(&mark, &heads))
        {
            log(
                ctx,
                &format!("{ws}: not cancelling after the merge: {fault}"),
            );
            continue;
        }
        cancel(ctx, &ws, &left);
    }
}

fn stacked(ctx: &Ctx<'_>, claims: &[Claim]) -> bool {
    claims.iter().any(|claim| {
        claim.branch.as_deref().is_some_and(|branch| {
            local_stacks(&ctx.env.root, &claim.repo)
                .map_or(true, |stacks| containing(&stacks, branch).is_some())
        })
    })
}

struct LeftRunning {
    merged_ms: i64,
    slug: String,
    runs: Vec<u64>,
}

fn left_running(ctx: &Ctx<'_>, claim: &Claim, head: &str) -> Result<Option<LeftRunning>, String> {
    let (Some(branch), Some(pr)) = (claim.branch.as_deref(), claim.pr) else {
        return Ok(None);
    };
    let spec = get_repo(ctx, &claim.repo).map_err(|fault| fault.to_string())?;
    let Ok(slug) = spec.url.parse::<GithubRepo>() else {
        return Ok(None);
    };
    let slug = slug.to_string();
    let number = pr.to_string();
    let view = gh_json(
        ctx,
        &["pr", "view", &number, "-R", &slug, "--json", "mergedAt"],
    )?;
    let Some(merged_at) = view.get("mergedAt").and_then(Value::as_str) else {
        return Ok(None);
    };
    let merged_ms = parse_utc(merged_at)
        .and_then(|ms| i64::try_from(ms).ok())
        .ok_or_else(|| format!("unreadable mergedAt '{merged_at}'"))?;
    let listed = gh_json(
        ctx,
        &[
            "run",
            "list",
            "-R",
            &slug,
            "--branch",
            branch,
            "--commit",
            head,
            "--limit",
            "100",
            "--json",
            "databaseId,status,createdAt,event",
        ],
    )?;

    Ok(Some(LeftRunning {
        merged_ms,
        runs: superseded_runs(&listed, merged_at),
        slug,
    }))
}

fn cancel(ctx: &mut Ctx<'_>, ws: &str, left: &LeftRunning) {
    let queue = ctx.env.meta().join("check-queue");

    match stop_checks_for(ws, &queue, kill_grace_ms(ctx), left.merged_ms) {
        Ok(0) => {}
        Ok(count) => {
            let why = format!("its PR merged, so {count} check(s) were stopped");
            journal(ctx).note(&Note::done(("sweep", "stop-checks"), &why).ws(ws));
            log(ctx, &format!("{ws} merged: stopped {count} check(s)"));
        }
        Err(fault) => log(ctx, &format!("{ws}: {fault}")),
    }
    for run in &left.runs {
        let id = run.to_string();
        let slug = &left.slug;

        let target = format!("{slug} run {id}");
        let what = ("sweep", "cancel-run");

        match gh(ctx, &["run", "cancel", &id, "-R", slug]) {
            Ok(_said) => {
                let note = Note::done(what, "its PR merged");
                journal(ctx).note(&note.ws(ws).target(&target));
                log(ctx, &format!("{ws} merged: cancelled {slug} run {id}"));
            }
            Err(fault) => {
                journal(ctx).note(&Note::failed(what, &fault).ws(ws).target(&target));
                log(ctx, &format!("{ws}: run {id} not cancelled: {fault}"));
            }
        }
    }
}

fn gh(ctx: &Ctx<'_>, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("gh");

    command.args(args).current_dir(&ctx.env.root);
    if let Some(path) = (ctx.var)("PATH") {
        command.env("PATH", path);
    }
    let done = ob_spawn::capture(&mut command, root_limits(&ctx.env.root).gh)
        .inspect(|done| ob_meter::gh::ran(args, (!done.success).then_some(done.stderr.as_str())))
        .map_err(|fault| fault.to_string())?;

    if done.success {
        Ok(done.stdout)
    } else {
        Err(done.stderr.trim().to_owned())
    }
}

fn gh_json(ctx: &Ctx<'_>, args: &[&str]) -> Result<Value, String> {
    serde_json::from_str(&gh(ctx, args)?).map_err(|fault| format!("gh: {fault}"))
}
