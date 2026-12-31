//! A pause that stops work: ask each item's agent to wrap up, freeze its workspace once it stops, and thaw it
//! on resume.

use ob_armada::{Armada, Item, Shelf};
use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::{Once, holds_unread};
use ob_inbox::push_once;
use ob_proto::state::IceboxReason;
use ob_ws::LaunchRole;
use serde_json::{Map, Value};

use super::store;
use crate::Ctx;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::journal;
use crate::order::{is_removing, pid_alive};
use crate::relaunch::agent_running;
use crate::state::{read_state_value, with_state, workspace, workspaces_of};
use crate::thaw::{start_thawed, thaw_in};
use crate::watch_deliver::can_open;

/// How long an ask nobody read holds back the freeze of an agent at rest.
const ASK_GRACE_MS: u64 = 10 * 60_000;

/// The record of `ws`, none when it is gone.
pub(super) fn record_of(ctx: &Ctx<'_>, ws: &str) -> Result<Option<Map<String, Value>>, Failure> {
    let Some(root) = read_state_value(ctx)? else {
        return Ok(None);
    };

    Ok(workspaces_of(&root)?
        .get(ws)
        .and_then(Value::as_object)
        .cloned())
}

/// Put back the pause's mark that a failed thaw dropped, so a later pass or removal tries again.
fn keep_paused(ctx: &mut Ctx<'_>, ws: &str, was: &Map<String, Value>) -> Result<(), Failure> {
    let Some(Value::Object(mut mark)) = was.get("iceboxed").cloned() else {
        return Ok(());
    };
    // the worktrees are back by now, and a thaw refuses to restore over one
    mark.shift_remove("dropped");

    with_state(ctx, |_ctx, state| {
        workspace(state, ws)?
            .entry("iceboxed")
            .or_insert(Value::Object(mark));
        Ok(())
    })
}

/// The icebox reason of `record`, none when it is not iceboxed.
fn reason_of(record: &Map<String, Value>) -> Option<&str> {
    let mark = record.get("iceboxed").filter(|mark| !mark.is_null())?;

    Some(
        mark.get("reason")
            .and_then(Value::as_str)
            .unwrap_or("frozen"),
    )
}

pub(super) fn paused_icebox(record: &Map<String, Value>) -> bool {
    reason_of(record) == Some(IceboxReason::ArmadaPaused.as_str())
}

/// Whether `record` is iceboxed by a pause.
pub(super) fn shelved(record: &Value) -> bool {
    record.pointer("/iceboxed/reason").and_then(Value::as_str)
        == Some(IceboxReason::ArmadaPaused.as_str())
}

/// Whether a pause stops the work in flight.
pub(super) fn freezes(ctx: &Ctx<'_>) -> bool {
    crate::next_major(ctx)
}

/// The armada whose pause holds `ws`: nothing may start or wake its agent. One thawed by hand is not held.
pub(crate) fn holding(ctx: &Ctx<'_>, ws: &str) -> Result<Option<String>, Failure> {
    if !freezes(ctx) {
        return Ok(None);
    }
    let held = |item: &Item| {
        item.workspace.as_deref() == Some(ws)
            && !item.status.landed()
            && item.shelf != Some(Shelf::Woken)
    };

    Ok(store::all(ctx)?
        .into_iter()
        .find(|armada| armada.paused && armada.items.iter().any(held))
        .map(|armada| armada.name))
}

fn set_shelf(ctx: &Ctx<'_>, name: &str, key: &str, shelf: Option<Shelf>) -> Result<(), Failure> {
    store::change(ctx, name, |armada| {
        if let Some(item) = armada.item_mut(key) {
            item.shelf = shelf;
        }

        Ok(())
    })
}

/// Tell `ws` once about the pause or resume `word` of `key`.
fn say(
    ctx: &Ctx<'_>,
    armada: &Armada,
    (ws, key, word): (&str, &str, &str),
    body: &str,
) -> Result<String, Failure> {
    let id = format!("armada:{}:{key}:{word}:{}", armada.name, armada.pauses);
    let once = Once {
        id: &id,
        category: "message",
        priority: 8,
        summary: "your armada paused or resumed",
        body,
        sender: ob_inbox::Sender::Orchestrator.key(),
    };

    if push_once(&ctx.env.meta(), ws, &once, &SystemPace) {
        Ok(id)
    } else {
        Err(Failure::say(format!("could not write {ws}'s inbox")))
    }
}

/// Whether the agent of `ws` sits between turns.
fn at_rest(ctx: &Ctx<'_>, ws: &str) -> bool {
    let now = serde_json::Number::from(ctx.now_ms)
        .as_f64()
        .unwrap_or_default();
    let alive = |pid: u32| pid_alive(u64::from(pid));

    matches!(
        ob_ws::agent_state(&ctx.env.meta(), ws, now, &alive).as_deref(),
        None | Some("empty" | "idle" | "done" | "end" | "waiting" | "login")
    )
}

/// Move `item` one step towards frozen; what was done, none while it is still wrapping up.
pub(super) fn freeze_item(
    ctx: &mut Ctx<'_>,
    armada: &Armada,
    item: &Item,
) -> Result<Option<String>, Failure> {
    let key = item.key();
    let ws = item.workspace.clone().unwrap_or_default();
    // one already iceboxed, for any reason, is left as it is
    let Some(record) = record_of(ctx, &ws)?.filter(|record| reason_of(record).is_none()) else {
        return Ok(None);
    };

    if agent_running(ctx, &ws) {
        let Some(Shelf::Asked(at)) = item.shelf else {
            let body = format!(
                "Armada {} is paused. Commit what you have, start nothing new and end your turn. Your workspace is then frozen until the armada resumes.",
                armada.name
            );

            say(ctx, armada, (&ws, &key, "pause"), &body)?;
            set_shelf(ctx, &armada.name, &key, Some(Shelf::Asked(ctx.now_ms)))?;

            return Ok(Some(format!("{key}: asked {ws} to wrap up")));
        };
        let id = format!("armada:{}:{key}:pause:{}", armada.name, armada.pauses);
        let heard = !holds_unread(&ctx.env.meta(), &ws, &id);

        if !at_rest(ctx, &ws) || !(heard || ctx.now_ms >= at.saturating_add(ASK_GRACE_MS)) {
            return Ok(None);
        }
    }
    let next = format!(
        "Armada {} resumed this workspace. Check each PR and branch, then continue",
        armada.name
    );

    freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: IceboxReason::ArmadaPaused.as_str(),
            blocked: None,
            next: &next,
            reclaim: Reclaim::default(),
            keeps_commits: false,
        },
    )?;
    set_shelf(ctx, &armada.name, &key, Some(Shelf::Frozen))?;
    let said = format!("{key}: froze {ws} for the pause");
    let note = Note::done(("armada", "freeze"), &said).ws(&ws);
    journal(ctx).note(&note.target(&armada.name));

    Ok(Some(said))
}

/// Carry `item` on after a pause: thaw what the pause froze, or tell an agent only asked to wrap up.
pub(super) fn resume_item(
    ctx: &mut Ctx<'_>,
    armada: &Armada,
    item: &Item,
) -> Result<String, Failure> {
    let ws = item.workspace.as_deref().unwrap_or_default();

    // thawed with no tab or server to take its agent, it would sit running with none
    if !can_open(ctx)
        && record_of(ctx, ws)?
            .is_some_and(|record| paused_icebox(&record) || lost_start(ctx, item, &record))
    {
        return Err(Failure::say(format!("nothing can take {ws}'s agent yet")));
    }
    carry_on(ctx, armada, item)?;
    set_shelf(ctx, &armada.name, &item.key(), None)?;

    Ok(format!("{}: resumed", item.key()))
}

/// Whether an earlier thaw of `item` dropped the pause's mark and never started its agent.
fn lost_start(ctx: &Ctx<'_>, item: &Item, record: &Map<String, Value>) -> bool {
    item.shelf == Some(Shelf::Frozen)
        && !item.status.landed()
        && reason_of(record).is_none()
        && item
            .workspace
            .as_deref()
            .is_some_and(|ws| !agent_running(ctx, ws))
}

/// The thaw or message of [`resume_item`], also for one taken out of its armada, which no later pass sees.
pub(super) fn carry_on(ctx: &mut Ctx<'_>, armada: &Armada, item: &Item) -> Result<(), Failure> {
    let key = item.key();
    let ws = item.workspace.clone().unwrap_or_default();
    let body = format!("Armada {} resumed. Continue {key}.", armada.name);
    let record = record_of(ctx, &ws)?;
    // no agent may start in worktrees another process is deleting
    if record
        .as_ref()
        .is_some_and(|record| is_removing(record, ctx.now_ms))
    {
        return Ok(());
    }
    let frozen = record.as_ref().is_some_and(paused_icebox);
    let lost = record
        .as_ref()
        .is_some_and(|record| lost_start(ctx, item, record));

    if let Some(record) = record.filter(|_| frozen) {
        say(ctx, armada, (&ws, &key, "resume"), &body)?;
        let thawed = thaw_in(ctx, &ws, &record, (LaunchRole::Implementer, None, true));
        if let Err(failure) = thawed {
            keep_paused(ctx, &ws, &record)?;
            return Err(failure);
        }
        let said = format!("{key}: thawed {ws}");
        let note = Note::done(("armada", "thaw"), &said).ws(&ws);
        journal(ctx).note(&note.target(&armada.name));
    } else if lost {
        say(ctx, armada, (&ws, &key, "resume"), &body)?;
        start_thawed(ctx, &ws, (LaunchRole::Implementer, None, true))?;
    } else if matches!(item.shelf, Some(Shelf::Asked(_))) {
        say(ctx, armada, (&ws, &key, "resume"), &body)?;
    }

    Ok(())
}
