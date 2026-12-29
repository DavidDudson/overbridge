//! `watch effect inbox-wake`: revive the workspace an unread inbox event waits for.
//!
//! Thaw an iceboxed one if its reason lets the event through, reopen an agentless one on its conversation,
//! restart a running one nothing can wake. Also handles blocker events, which senders only write.

use crate::journal;
use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::holds;
use ob_fs::inbox::{Once, Waiting, WakeClass, waking};
use ob_inbox::push_once;
use ob_mux::TabFocus;
use ob_proto::state::{IceboxReason, Iceboxed};
use ob_ws::LaunchRole;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::ORCHESTRATION;
use crate::order::is_removing;
use crate::relaunch::{agent_running, restart_stranded};
use crate::state::read_workspace;
use crate::thaw::thaw_in;
use crate::watch_deliver::{can_open, last_if_auto, reopen, watch_config};

type Record = Map<String, Value>;

/// How long a new event waits for the session that should take it, before that session counts as gone.
const DEAD_GRACE_MS: u64 = 60_000;
/// The gap between two tries, so a slow start or a failing thaw is not repeated every beat.
const RETRY_MS: u64 = 5 * 60_000;
const REOPENED_PROMPT: &str =
    "overbridge reopened this session for new inbox events. Act on the notices above";
const UNBLOCKED_PROMPT: &str = "overbridge thawed you for a new inbox event, which lifted your block. If you still wait on it, block again";

/// Whether the last try was long enough ago; records this one.
fn claim_try(ctx: &Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    let stamp = ctx.env.meta().join("inbox").join(format!("{ws}.woke"));
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|text| text.parse::<u64>().ok());

    if last.is_some_and(|at| ctx.now_ms < at.saturating_add(RETRY_MS)) {
        return Ok(false);
    }
    std::fs::write(&stamp, ctx.now_ms.to_string())
        .map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(true)
}

/// Whether the woken agent continues its last conversation.
fn resume_for(ctx: &Ctx<'_>, ws: &str, waiting: &[Waiting]) -> Result<bool, Failure> {
    let sessions = watch_config(ctx)?.sessions;
    let last = last_if_auto(ctx, ws, &sessions)?;

    Ok(any_resumes(waiting, sessions.keeps(sessions.wait, last)))
}

/// Any event that resumes wins: an ended wait or block by `wait`, another unless its sender asked for a new one.
fn any_resumes(waiting: &[Waiting], wait_resumes: bool) -> bool {
    waiting.iter().any(|event| {
        if event.unblock {
            wait_resumes
        } else {
            !event.fresh
        }
    })
}

/// The role a woken agent starts with: the check-wake one when only finished checks wait.
fn role_for(waiting: &[Waiting]) -> LaunchRole {
    if waiting.iter().all(|event| event.class == WakeClass::Check) {
        LaunchRole::CheckWake
    } else {
        LaunchRole::Implementer
    }
}

fn thaw_for(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Record,
    mark: &Iceboxed,
    waiting: &[Waiting],
) -> Result<bool, Failure> {
    let reason = mark.reason();

    if !ob_watch::thaws_any(mark, waiting) || !claim_try(ctx, ws)? {
        return Ok(false);
    }
    let note = (reason == IceboxReason::Blocked).then_some(UNBLOCKED_PROMPT);

    thaw_in(
        ctx,
        ws,
        record,
        (role_for(waiting), note, resume_for(ctx, ws, waiting)?),
        TabFocus::Background,
    )?;

    Ok(true)
}

fn woke(ctx: &Ctx<'_>, ws: &str, action: &'static str, why: &str) {
    journal(ctx).note(&Note::done(("watch", action), why).ws(ws));
}

/// Wake `ws` if an unread event calls for it; whether it was woken. `restart` is off while the watch is.
pub(crate) fn wake(ctx: &mut Ctx<'_>, ws: &str, restart: bool) -> Result<bool, Failure> {
    if !can_open(ctx) || ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws) {
        return Ok(false);
    }
    let record = read_workspace(ctx, ws)?;

    if is_removing(&record, ctx.now_ms) || record.get("admin").is_some_and(|mark| !mark.is_null()) {
        return Ok(false);
    }
    // the pause's own messages reach a live agent without this
    if crate::armada::shelve::holding(ctx, ws)?.is_some() {
        return Ok(false);
    }
    // nothing woken now could answer; the events stay unread until a login works
    if ob_fs::login::expired(&ctx.env.meta()) {
        return Ok(false);
    }
    let waiting = waking(&ctx.env.meta(), ws);

    if let Some(mark) = record.get("iceboxed").filter(|mark| !mark.is_null()) {
        let mark: Iceboxed = serde_json::from_value(mark.clone())
            .map_err(|fault| Failure::say(format!("{ws}: iceboxed: {fault}")))?;

        let thawed = thaw_for(ctx, ws, &record, &mark, &waiting)?;
        if thawed {
            woke(ctx, ws, "thaw", "thawed for an inbox event");
        }

        return Ok(thawed);
    }
    let overdue = waiting.iter().any(|event| {
        event.is_recent(ctx.now_ms) && event.at_ms.saturating_add(DEAD_GRACE_MS) <= ctx.now_ms
    });

    if !overdue || agent_running(ctx, ws) {
        let restarted = restart && restart_stranded(ctx, ws)?;
        if restarted {
            woke(
                ctx,
                ws,
                "restart",
                "restarted an agent that no waiter could wake",
            );
        }

        return Ok(restarted);
    }
    if !claim_try(ctx, ws)? {
        return Ok(false);
    }
    reopen(
        ctx,
        ws,
        &record,
        (
            role_for(&waiting),
            Some(REOPENED_PROMPT),
            resume_for(ctx, ws, &waiting)?,
        ),
    )?;
    woke(
        ctx,
        ws,
        "reopen",
        "reopened a stopped agent for an inbox event",
    );

    Ok(true)
}

/// Write that the blocker of `ws` merged, or broke, once per block: the waker thaws it.
pub(crate) fn tell_blocker(
    ctx: &Ctx<'_>,
    ws: &str,
    merged: bool,
    prompt: &str,
) -> Result<bool, Failure> {
    let record = read_workspace(ctx, ws)?;
    let since = record
        .get("iceboxed")
        .and_then(|mark| mark.get("since"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (category, priority, summary, kind) = if merged {
        ("next-stack", 5, "your blocker merged", "merged")
    } else {
        ("ci-failure", 1, "your blocker broke", "broke")
    };
    let id = format!("blocker:{since}:{kind}");
    let once = Once {
        id: &id,
        category,
        priority,
        summary,
        body: prompt,
    };

    let told = holds(&ctx.env.meta(), ws, &id);

    if push_once(&ctx.env.meta(), ws, &once, &SystemPace) {
        return Ok(!told);
    }

    Err(Failure::say(format!("could not write {ws}'s inbox")))
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::{Waiting, WakeClass, any_resumes};

    #[rstest]
    #[case::marked_fresh(&[(false, true)], true, false)]
    #[case::unmarked(&[(false, false)], false, true)]
    #[case::unblock_by_wait(&[(true, false)], false, false)]
    #[case::unblock_resumes(&[(true, false)], true, true)]
    #[case::any_resume_wins(&[(false, true), (true, false)], true, true)]
    #[case::all_fresh(&[(false, true), (true, false)], false, false)]
    fn any_event_that_resumes_wins(
        #[case] events: &[(bool, bool)],
        #[case] wait: bool,
        #[case] resumed: bool,
    ) {
        let waiting: Vec<Waiting> = events
            .iter()
            .map(|&(unblock, fresh)| Waiting {
                class: WakeClass::Task,
                unblock,
                fresh,
                at_ms: 0,
            })
            .collect();

        assert_eq!(any_resumes(&waiting, wait), resumed);
    }
}
