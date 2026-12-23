//! `watch effect inbox-wake`: bring back the workspace an unread inbox event waits for. An iceboxed one is thawed when its
//! reason lets that event through, one with no running agent is reopened on its conversation, and a running one that nothing
//! can wake is restarted. Also the blocker events, which senders only write.

use ob_fs::SystemPace;
use ob_fs::inbox::{Once, Waiting, WakeClass, hooked, mark_read, peek_unread, push_once, waking};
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
use crate::watch_deliver::reopen;

type Record = Map<String, Value>;

/// How long a new event waits for the session that should take it, before that session counts as gone.
const DEAD_GRACE_MS: u64 = 60_000;
/// The gap between two tries, so a slow start or a failing thaw is not repeated every beat.
const RETRY_MS: u64 = 5 * 60_000;
/// What `take_unread` may give an agent that has no inbox hook.
const PROMPT_LIMIT: usize = 9_000;
const REOPENED_PROMPT: &str =
    "overbridge reopened this session for new inbox events; act on the notices above";
const UNBLOCKED_PROMPT: &str = "overbridge thawed you for a new inbox event, which lifted your block; if you still wait on it, block again";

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

/// Run `open` with the opening message: `default` for an agent whose hooks deliver the events, else the events themselves,
/// marked read only once it opened.
fn with_events(
    ctx: &mut Ctx<'_>,
    ws: &str,
    default: Option<&str>,
    open: impl FnOnce(&mut Ctx<'_>, Option<&str>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let meta = ctx.env.meta();

    if hooked(&meta, ws) {
        return open(ctx, default);
    }
    let events = peek_unread(&meta, ws, PROMPT_LIMIT);

    open(ctx, events.as_ref().map(|events| events.text.as_str()))?;
    // only what the prompt held; left unread on a failed write, they are offered again rather than lost
    if let Some(events) = events {
        let _marked = mark_read(&meta, ws, &events.ids, &SystemPace, ctx.now_ms);
    }

    Ok(())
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

    with_events(ctx, ws, note, |ctx, prompt| {
        thaw_in(
            ctx,
            ws,
            record,
            (role_for(waiting), prompt),
            TabFocus::Background,
        )
    })?;

    Ok(true)
}

/// Wake `ws` if an unread event calls for it; whether it was woken. `restart` is off while the watch is.
pub(crate) fn wake(ctx: &mut Ctx<'_>, ws: &str, restart: bool) -> Result<bool, Failure> {
    if !ctx.mux.in_session() || ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws) {
        return Ok(false);
    }
    let record = read_workspace(ctx, ws)?;

    if is_removing(&record, ctx.now_ms) || record.get("admin").is_some_and(|mark| !mark.is_null()) {
        return Ok(false);
    }
    let waiting = waking(&ctx.env.meta(), ws);

    if let Some(mark) = record.get("iceboxed").filter(|mark| !mark.is_null()) {
        let mark: Iceboxed = serde_json::from_value(mark.clone())
            .map_err(|fault| Failure::say(format!("{ws}: iceboxed: {fault}")))?;

        return thaw_for(ctx, ws, &record, &mark, &waiting);
    }
    let overdue = waiting.iter().any(|event| {
        event.is_recent(ctx.now_ms) && event.at_ms.saturating_add(DEAD_GRACE_MS) <= ctx.now_ms
    });

    if !overdue || agent_running(ctx, ws) {
        return if restart {
            restart_stranded(ctx, ws)
        } else {
            Ok(false)
        };
    }
    if !claim_try(ctx, ws)? {
        return Ok(false);
    }
    with_events(ctx, ws, Some(REOPENED_PROMPT), |ctx, prompt| {
        reopen(ctx, ws, &record, (role_for(&waiting), prompt)).map(drop)
    })?;

    Ok(true)
}

/// Write that the blocker of `ws` merged, or broke, once per block: the waker thaws it.
pub(crate) fn tell_blocker(
    ctx: &Ctx<'_>,
    ws: &str,
    merged: bool,
    prompt: &str,
) -> Result<(), Failure> {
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

    if push_once(&ctx.env.meta(), ws, &once, &SystemPace) {
        return Ok(());
    }

    Err(Failure::say(format!("could not write {ws}'s inbox")))
}
