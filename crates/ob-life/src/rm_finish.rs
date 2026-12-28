//! `rm <name> --background-finish`: the worker that finishes a removal `begin_removal` started.
//!
//! It waits for the tab to close, checks from the network that the workspace is still cleanable (a kill skips
//! that), stops its apps, keeps its links for stats and removes it. A failure restores the workspace, error on
//! its card and tab reopened. Every outcome goes in the sidebar's cleanup log.

use ob_ws::LaunchRole;
use std::time::{Duration, Instant};

use ob_cli::Env;
use ob_fs::{Pace as _, SystemPace};
use ob_mux::{Mux, TabFocus};
use ob_proc::tree::is_orchestration_tab;
use ob_pty::supervise::now_ms;
use serde_json::Value;

use crate::Ctx;
use crate::cleanup_log::{CleanupRecord, Outcome, record_cleanup};
use crate::failure::Failure;
use crate::opening::{Opening, log, open_tab, tab_command};
use crate::rm::{RemoveIo, claims_of, limits, listed_workspaces, millis, remove_workspace};
use crate::rm_apps::stop_apps;
use crate::rm_cache::{Record, claimed_cache, held_top, pr_fate, sidebar_label};
use crate::rm_outcome::{Removal, ending_of};
use crate::rm_recheck::{Kept, Subject, cleanable, created_ms, field_truthy, recorded_stage};
use crate::rm_types::{RemoveError, failed, from_failure, orchestration_refusal};
use crate::rm_unsaved::{Site, no_unsaved_work, refresh};
use crate::state::update_state;
use crate::up::headless;

/// The cause a removal is credited to when its mark names none.
const DEFAULT_CAUSE: &str = "cleanup";
/// The cause that removes whatever its git or PR state.
pub(crate) const KILL: &str = "kill";

/// Wait for `ws`'s tab to close, so nothing in it still writes to the worktree; gives up after `timeout`.
fn wait_tab_gone(mux: &dyn Mux, ws: &str, timeout: Duration, poll: Duration) {
    let started = Instant::now();

    while mux.tabs().iter().any(|tab| tab == ws) && started.elapsed() < timeout {
        SystemPace.pause(poll);
    }
}

/// The record of `ws` in state, or the failure for a workspace it does not list.
fn read_record(env: &Env, ws: &str) -> Result<Record, RemoveError> {
    listed_workspaces(env)?
        .get(ws)
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| failed(format!("no workspace '{ws}'")))
}

/// Re-read `ws` from the network and fail when it is no longer cleanable.
fn recheck_cleanable(
    ctx: &mut Ctx<'_>,
    ws: &str,
    git_limit: Duration,
) -> Result<Option<Record>, RemoveError> {
    let record = read_record(ctx.env, ws)?;
    let claims = claims_of(ws, &record)?;
    let site = Site {
        env: ctx.env,
        ws,
        claims: &claims,
    };

    let obd = ctx.obd.map(|api| -> &dyn crate::SessionApi { api });

    let top = refresh(&site, obd, &mut *ctx.err);
    let record = read_record(ctx.env, ws)?;
    let subject = Subject {
        site: &site,
        record: &record,
        top: top.as_ref(),
        now_ms: now_ms(),
        git_limit,
    };
    let verdict = cleanable(&subject).or_else(|kept| {
        if !field_truthy(&record, "review") {
            Err(kept)
        } else if no_unsaved_work(&site, &ob_git::Git::default(), top.as_ref()) {
            Ok(())
        } else {
            Err(Kept::Unsaved)
        }
    });

    verdict
        .map(|()| top)
        .map_err(|kept| failed(format!("{ws} {kept}; not removed")))
}

/// What the worker does once the tab is gone: everything up to and including the removal and its log line.
struct Job<'job> {
    ws: &'job str,
    label: &'job str,
    cause: &'job str,
    created: u64,
}

fn attempt(ctx: &mut Ctx<'_>, job: &Job<'_>) -> Result<(), RemoveError> {
    let (env, ws) = (ctx.env, job.ws);
    let section = limits(&env.root)?;
    let kill = job.cause == KILL;

    if ctx.mux.in_session() {
        wait_tab_gone(
            ctx.mux,
            ws,
            millis(section.tab_gone_timeout),
            millis(section.tab_gone_poll),
        );
    }

    let checked = if kill {
        None
    } else {
        recheck_cleanable(ctx, ws, millis(section.git_timeout))?
    };
    let claims = claims_of(ws, &read_record(env, ws)?)?;

    let repos: Vec<String> = claims.iter().map(|claim| claim.repo.clone()).collect();

    stop_apps(&env.root, ws, &repos)?;
    // a removal must not fail for want of a link snapshot
    let meta = env.meta();
    let top =
        checked.or_else(|| held_top(ctx.obd.map(|api| -> &dyn crate::SessionApi { api }), ws));
    let held = top.clone().map(Value::Object);
    drop(ob_history_native::snapshot_links(
        &env.meta(),
        ws,
        held.as_ref(),
    ));
    let record = read_record(env, ws)?;
    let ending = ending_of(
        env,
        ws,
        &Removal {
            record: &record,
            top: top.as_ref(),
            cause: job.cause,
            obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
        },
    );
    let fate = pr_fate(&claimed_cache(top.unwrap_or_default(), &claims));
    let stage = recorded_stage(&meta, ws, job.created);
    let mut io = RemoveIo {
        err: &mut *ctx.err,
        mux: ctx.mux,
        var: ctx.var,
        obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
    };

    remove_workspace(env, ws, kill, &mut io)?;
    // as the cleanup log: the workspace is gone, so a record that cannot be written fails nothing
    drop(ob_fs::outcome::finish(&meta, ws, ending));
    // the workspace is gone, so a log that cannot be written must not turn the removal into a failure
    drop(record_cleanup(
        &meta,
        &CleanupRecord {
            ws: ws.to_owned(),
            label: job.label.to_owned(),
            at_ms: now_ms(),
            outcome: Outcome::Removed,
            cause: job.cause.to_owned(),
            stage: stage.map(str::to_owned),
            pr: fate.map(str::to_owned),
        },
    ));

    Ok(())
}

/// Bring `ws` back after a failed removal: no longer removing, the error on its card, its tab reopened.
fn restore(ctx: &mut Ctx<'_>, ws: &str, error: &str) {
    let meta = ctx.env.meta();
    let kept = update_state(&meta, |state| {
        let Some(found) = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .and_then(|all| all.get_mut(ws))
            .and_then(Value::as_object_mut)
        else {
            return Ok(false);
        };
        let failures = found
            .get("removeFailures")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .saturating_add(1);

        found.shift_remove("removing");
        found.insert("removeError".to_owned(), Value::from(error));
        found.insert(
            "removeErrorAt".to_owned(),
            Value::from(ob_time::iso_text(now_ms())),
        );
        found.insert("removeFailures".to_owned(), Value::from(failures));

        Ok(true)
    })
    .unwrap_or(false);

    if !(kept && (ctx.mux.in_session() || headless(ctx).is_some())) {
        return;
    }
    let Ok(record) = read_record(ctx.env, ws) else {
        return;
    };
    // a paused workspace has no agent to start again
    if !ctx.mux.in_session() && record.contains_key("iceboxed") {
        return;
    }
    let opened = open_tab(
        ctx,
        &Opening {
            ws,
            record: &record,
            prompt: None,
            resume: !ctx.mux.in_session(),
            focus: TabFocus::Background,
            role: LaunchRole::Implementer,
        },
    );

    if opened.is_ok_and(|result| result.ok) {
        return;
    }
    // best effort, so the recorded removal error is not masked; nobody reads this detached worker's log, so the card gets the recovery command
    let hint = format!("{ws} has no tab. Open it with: {}", tab_command(ws, None));

    log(ctx, &hint);
    let noted = update_state(&meta, |state| {
        if let Some(found) = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .and_then(|all| all.get_mut(ws))
            .and_then(Value::as_object_mut)
        {
            found.insert(
                "removeError".to_owned(),
                Value::from(format!("{error} ({hint})")),
            );
        }

        Ok(())
    });

    if let Err(fault) = noted {
        log(
            ctx,
            &format!(
                "could not record the recovery hint: {}",
                from_failure(fault)
            ),
        );
    }
}

/// `rm <ws> --background-finish`.
pub(crate) fn finish_removal(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    if is_orchestration_tab(ws) {
        return Err(Failure::say(orchestration_refusal(ws)));
    }
    let listed =
        listed_workspaces(ctx.env).map_err(|RemoveError::Failed(text)| Failure::say(text))?;
    let record = listed.get(ws).and_then(Value::as_object);
    let held = held_top(ctx.obd.map(|api| -> &dyn crate::SessionApi { api }), ws);
    let label = sidebar_label(ws, &held.unwrap_or_default());
    let cause = record
        .and_then(|found| found.get("removing")?.get("cause")?.as_str())
        .unwrap_or(DEFAULT_CAUSE)
        .to_owned();
    let job = Job {
        ws,
        label: &label,
        cause: &cause,
        created: record.map_or(0, created_ms),
    };

    let Err(RemoveError::Failed(error)) = attempt(ctx, &job) else {
        return Ok(());
    };

    restore(ctx, ws, &error);
    // the failure is already what the caller reports; a log that cannot be written adds nothing
    drop(record_cleanup(
        &ctx.env.meta(),
        &CleanupRecord {
            ws: ws.to_owned(),
            label,
            at_ms: now_ms(),
            outcome: Outcome::Failed,
            cause,
            stage: None,
            pr: None,
        },
    ));

    Err(Failure::say(error))
}
