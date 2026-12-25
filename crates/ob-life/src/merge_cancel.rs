use std::process::Command;

use ob_checkq::run::stop_checks_for;
use ob_ids::GithubRepo;
use ob_proto::state::State;
use ob_stacks::{containing, local_stacks};
use ob_sweep::{superseded_runs, sweep_candidates};
use serde_json::Value;

use crate::Ctx;
use crate::add::get_repo;
use crate::cleanup::root_limits;
use crate::icebox::kill_grace_ms;
use crate::opening::log;
use crate::order::pid_alive;
use crate::rm::claims_of;
use crate::rm_cache::{claimed_cache, read_top_cache};
use crate::rm_types::Claim;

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
        let cache = claimed_cache(read_top_cache(&ctx.env.meta(), &ws), &claims);
        let Some(merged) = cache.get("merged").filter(|found| found.is_object()) else {
            continue;
        };
        let marks = ctx.env.meta().join("merge-cancelled");
        let mark = marks.join(format!("{ws}.json"));
        let heads = merged.to_string();

        if std::fs::read_to_string(&mark).is_ok_and(|done| done == heads) || stacked(ctx, &claims) {
            continue;
        }
        if let Err(fault) =
            std::fs::create_dir_all(&marks).and_then(|()| std::fs::write(&mark, &heads))
        {
            log(
                ctx,
                &format!("{ws}: not cancelling after the merge: {fault}"),
            );
            continue;
        }
        match stop_checks_for(&ws, &ctx.env.meta().join("check-queue"), kill_grace_ms(ctx)) {
            Ok(0) => {}
            Ok(count) => log(ctx, &format!("{ws} merged: stopped {count} check(s)")),
            Err(fault) => log(ctx, &format!("{ws}: {fault}")),
        }
        for claim in &claims {
            if let Some(head) = merged.get(&claim.repo).and_then(Value::as_str)
                && let Err(fault) = cancel_runs(ctx, &ws, claim, head)
            {
                log(ctx, &format!("{ws}: CI runs not cancelled: {fault}"));
            }
        }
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

fn cancel_runs(ctx: &mut Ctx<'_>, ws: &str, claim: &Claim, head: &str) -> Result<(), String> {
    let (Some(branch), Some(pr)) = (claim.branch.as_deref(), claim.pr) else {
        return Ok(());
    };
    let spec =
        get_repo(ctx, &claim.repo).map_err(|_unknown| format!("no repo '{}'", claim.repo))?;
    let Ok(slug) = spec.url.parse::<GithubRepo>() else {
        return Ok(());
    };
    let slug = slug.to_string();
    let number = pr.to_string();
    let view = gh_json(
        ctx,
        &["pr", "view", &number, "-R", &slug, "--json", "mergedAt"],
    )?;
    let Some(merged_at) = view.get("mergedAt").and_then(Value::as_str) else {
        return Ok(());
    };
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
            "databaseId,status,createdAt",
        ],
    )?;

    for run in superseded_runs(&listed, merged_at) {
        let id = run.to_string();

        match gh(ctx, &["run", "cancel", &id, "-R", &slug]) {
            Ok(_said) => log(ctx, &format!("{ws} merged: cancelled {slug} run {id}")),
            Err(fault) => log(ctx, &format!("{ws}: run {id} not cancelled: {fault}")),
        }
    }

    Ok(())
}

fn gh(ctx: &Ctx<'_>, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("gh");

    command.args(args).current_dir(&ctx.env.root);
    if let Some(path) = (ctx.var)("PATH") {
        command.env("PATH", path);
    }
    let done = ob_spawn::capture(&mut command, root_limits(&ctx.env.root).gh)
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
