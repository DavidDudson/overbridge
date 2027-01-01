//! `watch effect deliver`: a watched PR's task goes to a running agent's inbox, a server session (last conversation) or a recreated
//! workspace on the PR's branch. A conflict may merge and push with no agent (`watch.auto-sync`). A reopened agent starts on a
//! new conversation or the last one by what woke it (`watch.session`).

use std::process::Command;
use std::time::Duration;

use ob_automation::Note;
use ob_fs::{Pace as _, SystemPace};
use ob_git::GitRead as _;
use ob_inbox::Notice;
use ob_inbox::{Raise, raise};
use ob_proto::state::TaskKind;
use ob_proto::state::WatchEntry;
use ob_watch::{Cause, CauseKind, LastSession, Sessions, WatchConfig};
use ob_ws::LaunchRole;
use serde_json::Value;

use crate::Ctx;
use crate::add::{GIT_LIMIT, add_repo, scaffold};
use crate::checkout::{Options, checkout};
use crate::failure::Failure;
use crate::layout::own_command;
use crate::new::{Origin, create_workspace};
use crate::opening::{Opening, open_tab};
use crate::relaunch::agent_running;
use crate::rm::remove_workspace;
use crate::session_agent::{self, Ensured};
use crate::state::{agent_of, read_state_value, repo_names, with_state, workspace, workspaces_of};
use crate::up::headless;
use crate::watch_session::last_session;
use crate::{RemoveError, RemoveIo, SessionApi};

/// Under the five minutes obd gives a delivery, so a slow sync dies before the retry starts.
const AUTO_SYNC_LIMIT: Duration = Duration::from_mins(4);

type Record = serde_json::Map<String, Value>;

/// The record of `ws`, none when it is not a workspace.
fn record_of(ctx: &Ctx<'_>, ws: &str) -> Result<Option<Record>, Failure> {
    let Some(root) = read_state_value(ctx)? else {
        return Ok(None);
    };

    Ok(workspaces_of(&root)?
        .get(ws)
        .and_then(Value::as_object)
        .cloned())
}

pub(crate) fn watch_config(ctx: &Ctx<'_>) -> Result<WatchConfig, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let settings = layers.to_json();

    Ok(WatchConfig::from_json(
        settings.get("watch").unwrap_or(&Value::Null),
    ))
}

fn conflict_only(causes: &[Cause]) -> bool {
    !causes.is_empty() && causes.iter().all(|cause| cause.kind == CauseKind::Conflict)
}

/// The last conversation of `ws`, read only when a wake type is set to `auto`.
pub(crate) fn last_if_auto(
    ctx: &Ctx<'_>,
    ws: &str,
    sessions: &Sessions,
) -> Result<Option<LastSession>, Failure> {
    if !sessions.uses_auto() {
        return Ok(None);
    }
    let Some(record) = record_of(ctx, ws)? else {
        return Ok(None);
    };

    Ok(last_session(ctx, ws, &repo_names(&record)?))
}

/// Whether the agent of `ws` reopened for `causes` continues its last conversation.
fn resumes(ctx: &Ctx<'_>, ws: &str, causes: &[Cause]) -> Result<bool, Failure> {
    let sessions = watch_config(ctx)?.sessions;
    let last = last_if_auto(ctx, ws, &sessions)?;

    Ok(sessions.resumes(causes, last))
}

/// Merge and push `entry`'s branch with no agent; whether that settled it. A failure leaves it to the agent.
fn auto_sync(ctx: &Ctx<'_>, entry: &WatchEntry) -> bool {
    let dir = ctx.env.root.join(&entry.ws).join(&entry.repo);
    let head = ob_git::Git::default().current_branch(&dir);

    // the worktree may have moved to another claimed branch since the PR was recorded
    if head.as_deref() != Some(entry.branch.as_str()) {
        return false;
    }
    // a merge already under way is someone's work, never ours to abort
    let merging = || {
        ob_git::git_text(
            &dir,
            &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
            GIT_LIMIT,
        )
        .is_some()
    };

    if merging() {
        return false;
    }
    let own = own_command(ctx);
    let Some((program, words)) = own.split_first() else {
        return false;
    };
    let mut command = Command::new(program);
    command
        .args(words)
        .args(["sync-main", "--auto"])
        .current_dir(&dir)
        .env("OVERBRIDGE_ROOT", &ctx.env.root)
        .env("OVERBRIDGE_NAME", &entry.ws);
    let pushed = ob_spawn::capture_group(&mut command, AUTO_SYNC_LIMIT)
        .ok()
        .filter(|ran| ran.success)
        .and_then(|ran| serde_json::from_str::<Value>(&ran.stdout).ok())
        .is_some_and(|found| found.get("pushed") == Some(&Value::Bool(true)));

    // a sync killed at its limit never reaches its own abort
    if !pushed && merging() && ob_git::git_text(&dir, &["merge", "--abort"], GIT_LIMIT).is_none() {
        let note = Note::failed(
            ("watch", "auto-sync"),
            "could not abort the unfinished merge",
        );
        crate::journal(ctx).note(&note.ws(&entry.ws));
    }

    if pushed {
        let note = Note::done(("watch", "auto-sync"), "the conflict merged with no agent");
        crate::journal(ctx).note(&note.ws(&entry.ws));
    }

    pushed
}

/// Start `ws`'s agent with `prompt`; a refusal fails, so the trigger stays unfired.
pub(crate) fn open_or_fail(
    ctx: &mut Ctx<'_>,
    ws: &str,
    (role, resume): (LaunchRole, bool),
    prompt: Option<&str>,
) -> Result<(), Failure> {
    record_of(ctx, ws)?.ok_or_else(|| Failure::say(format!("no workspace '{ws}'")))?;

    open_tab(
        ctx,
        &Opening {
            ws,
            prompt,
            resume,
            role,
        },
    )
    .map_err(|why| Failure::say(format!("could not start {ws}'s agent: {why}")))
}

/// Recreate a removed watched workspace: same name, agent and launch, holding the PR's branch.
fn respawn(ctx: &mut Ctx<'_>, entry: &WatchEntry) -> Result<(), Failure> {
    let ws = entry.ws.as_str();

    create_workspace(
        ctx,
        ws,
        &[],
        entry.agent.as_ref().map(ob_proto::state::AgentKind::as_str),
        Origin::Revive,
    )?;

    let reference = format!("#{}", entry.pr);
    // the add fetches, so the checkout does not
    let options = Options {
        fetch: false,
        ..Options::plain()
    };
    let held = add_repo(ctx, &entry.repo, Some(ws))
        .and_then(|()| checkout(ctx, (ws, &entry.repo), &reference, &options));

    if let Err(fault) = held {
        let mut io = RemoveIo {
            bots: ctx.bots,
            err: &mut *ctx.err,
            var: ctx.var,
            obd: ctx.obd.map(|api| -> &dyn SessionApi { api }),
            tops: ctx.tops,
        };

        // the add's or checkout's own failure is the one to report
        match remove_workspace(ctx.env, ws, true, &mut io) {
            Ok(()) | Err(RemoveError::Failed(_)) => {}
        }

        return Err(fault);
    }

    if let Some(launch) = &entry.launch {
        let value = serde_json::to_value(launch)
            .map_err(|fault| Failure::say(format!("launch: {fault}")))?;

        with_state(ctx, |_ctx, state| {
            workspace(state, ws)?.insert("launch".to_owned(), value);

            Ok(())
        })?;
    }

    scaffold(ctx, ws)
}

/// The inbox notice of a watch message: that of its most urgent cause.
pub(crate) fn notice_of(causes: &[Cause]) -> Notice {
    match causes.iter().map(|cause| cause.kind).min() {
        Some(CauseKind::Retarget | CauseKind::Conflict) => Notice::Conflict,
        Some(CauseKind::Ci) => Notice::Ci,
        Some(CauseKind::Review) | None => Notice::Task,
    }
}

fn asked_of(cause: &Cause) -> Raise {
    let at = format!("{}#{}", cause.repo, cause.pr);
    let (source, kind, title) = match cause.kind {
        CauseKind::Retarget => (
            "retarget",
            TaskKind::Conflict,
            format!("retarget off the merged parent on {at}"),
        ),
        CauseKind::Conflict => (
            "conflict",
            TaskKind::Conflict,
            format!("resolve the merge conflict on {at}"),
        ),
        CauseKind::Ci => ("ci", TaskKind::Ci, format!("fix CI on {at}")),
        CauseKind::Review => (
            "review",
            TaskKind::Ack,
            format!("answer the review comments on {at}"),
        ),
    };

    Raise {
        source: format!("{source}:{at}"),
        kind,
        title,
        automated: true,
    }
}

/// Open or reopen the task of each cause. Delivery goes on when they are not written; the return says why, or is empty.
pub(crate) fn raise_causes(ctx: &Ctx<'_>, ws: &str, causes: &[Cause]) -> String {
    let asked: Vec<Raise> = causes.iter().map(asked_of).collect();

    raise(&ctx.env.meta(), ws, &asked, &SystemPace)
        .err()
        .map_or_else(String::new, |why| format!("; tasks not written: {why}"))
}

/// Put the watch's message about `causes` in the inbox of `ws`.
fn tell_causes(
    ctx: &Ctx<'_>,
    ws: &str,
    causes: &[Cause],
    prompt: &str,
    fresh: bool,
) -> Result<(), Failure> {
    let groups: Vec<String> = causes.iter().map(Cause::group).collect();
    let said = (notice_of(causes), prompt, fresh);

    if ob_inbox::push_grouped(&ctx.env.meta(), ws, said, &groups, &SystemPace) {
        return Ok(());
    }

    Err(Failure::say(format!("could not write {ws}'s inbox")))
}

/// Whether an agent can be brought up on the server.
pub(crate) const fn can_open(ctx: &Ctx<'_>) -> bool {
    headless(ctx).is_some()
}

/// Start the agent of `ws` on the server on `prompt`; one already running is told through its inbox.
fn hand_to_server(
    ctx: &Ctx<'_>,
    api: &dyn SessionApi,
    (ws, role): (&str, LaunchRole),
    prompt: &str,
    causes: &[Cause],
) -> Result<String, Failure> {
    let pause = |delay| SystemPace.pause(delay);
    let resume = resumes(ctx, ws, causes)?;
    let ensured = session_agent::ensure(api, &pause, ws, (Some(prompt), resume, role))
        .map_err(|why| Failure::say(format!("could not start {ws}'s agent: {why}")))?;
    let missed = raise_causes(ctx, ws, causes);

    match ensured {
        Ensured::Started => {
            let groups: Vec<String> = causes.iter().map(Cause::group).collect();
            // the launch prompt says it: what it repeats only has to stop waiting
            let _superseded = ob_fs::inbox::regroup(&ctx.env.meta(), ws, "", &groups, &SystemPace);

            Ok(format!("reopened {ws}'s agent{missed}"))
        }
        Ensured::Running => {
            tell_causes(ctx, ws, causes, prompt, false)?;

            Ok(format!("sent the task to {ws}'s agent{missed}"))
        }
    }
}

/// Tell the live agent of `ws` `prompt`, or start it on the server; what was done.
pub(crate) fn deliver_to(
    ctx: &Ctx<'_>,
    ws: &str,
    role: LaunchRole,
    prompt: &str,
    causes: &[Cause],
) -> Result<String, Failure> {
    let Some(api) = headless(ctx) else {
        return Err(Failure::say(format!("no server to start {ws}'s agent on")));
    };
    let record =
        record_of(ctx, ws)?.ok_or_else(|| Failure::say(format!("{ws} is not a workspace")))?;

    // the waker thaws it, when its reason lets a task through
    if record.get("iceboxed").is_some_and(|mark| !mark.is_null()) {
        let missed = raise_causes(ctx, ws, causes);
        let fresh = !resumes(ctx, ws, causes)?;
        tell_causes(ctx, ws, causes, prompt, fresh)?;

        return Ok(format!("left the task in {ws}'s inbox{missed}"));
    }
    if agent_running(ctx, ws) {
        let missed = raise_causes(ctx, ws, causes);
        tell_causes(ctx, ws, causes, prompt, false)?;

        return Ok(format!(
            "sent the task to {} in {ws}{missed}",
            agent_of(&record)?
        ));
    }

    hand_to_server(ctx, api, (ws, role), prompt, causes)
}

/// Fail for a workspace a paused armada holds: nothing from the watch starts or wakes its agent.
pub(crate) fn refuse_paused(ctx: &Ctx<'_>, ws: &str) -> Result<(), Failure> {
    crate::armada::shelve::holding(ctx, ws)?.map_or(Ok(()), |armada| {
        Err(Failure::say(format!(
            "armada {armada} is paused, so {ws} is left alone"
        )))
    })
}

/// Fail while the Claude login is expired: an agent started now could not answer.
pub(crate) fn refuse_logged_out(ctx: &Ctx<'_>) -> Result<(), Failure> {
    if ob_fs::login::expired(&ctx.env.meta()) {
        return Err(Failure::say(
            "the Claude login expired: run /login in any agent",
        ));
    }

    Ok(())
}

/// Hand `prompt` to `entry`'s workspace; what was done.
pub(crate) fn deliver(
    ctx: &mut Ctx<'_>,
    entry: &WatchEntry,
    prompt: &str,
    causes: &[Cause],
) -> Result<String, Failure> {
    // with no server nothing starts and the open still says ok, so the task would be lost
    if !can_open(ctx) {
        return Err(Failure::say(format!(
            "no server to start {}'s agent on",
            entry.ws
        )));
    }

    // unfired, so the task goes once it resumes
    refuse_paused(ctx, &entry.ws)?;

    let sync = conflict_only(causes) && watch_config(ctx)?.auto_sync;
    let record = record_of(ctx, &entry.ws)?;

    if let Some(record) = &record
        && sync
        && record.get("iceboxed").is_none_or(Value::is_null)
        && !agent_running(ctx, &entry.ws)
        && auto_sync(ctx, entry)
    {
        return Ok(format!("merged {} with no agent", entry.ws));
    }
    refuse_logged_out(ctx)?;

    if record.is_none() {
        respawn(ctx, entry)?;

        if sync && auto_sync(ctx, entry) {
            let mut io = RemoveIo {
                bots: ctx.bots,
                err: &mut *ctx.err,
                var: ctx.var,
                obd: ctx.obd.map(|api| -> &dyn SessionApi { api }),
                tops: ctx.tops,
            };
            // it was recreated only for this merge
            let kept = remove_workspace(ctx.env, &entry.ws, false, &mut io)
                .err()
                .map_or("", |_| "; its workspace was kept");

            return Ok(format!("merged {} with no agent{kept}", entry.ws));
        }
        let resume = resumes(ctx, &entry.ws, causes)?;
        open_or_fail(
            ctx,
            &entry.ws,
            (LaunchRole::Implementer, resume),
            Some(prompt),
        )?;
        let missed = raise_causes(ctx, &entry.ws, causes);

        return Ok(format!(
            "recreated {} on {}{missed}",
            entry.ws, entry.branch
        ));
    }

    deliver_to(ctx, &entry.ws, LaunchRole::Implementer, prompt, causes)
}
