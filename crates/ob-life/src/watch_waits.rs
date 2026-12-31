//! The blockers pass for waits: one inbox event and task per workspace whose waits ended, then the waits are
//! cleared.

use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::Once;
use ob_inbox::{Raise, push_once, raise};
use ob_proto::state::{State, TaskKind, Workspace};
use ob_watch::{BlockReads, WaitEnd, gone_blocks, stranding, wait_ends, waiting};
use serde_json::json;

use crate::failure::Failure;
use crate::journal;
use crate::state::{with_state, workspace};
use crate::wait_reads::wait_reads;
use crate::watch_fault::said;
use crate::{Ctx, next_major};

/// One event, delivered once per `id`, and the task to act on it. Whether it was new.
fn send(ctx: &mut Ctx<'_>, ws: &str, once: &Once<'_>, title: String) -> Result<bool, Failure> {
    if ob_fs::inbox::holds(&ctx.env.meta(), ws, once.id) {
        return Ok(false);
    }
    if !push_once(&ctx.env.meta(), ws, once, &SystemPace) {
        return Err(Failure::say(format!("could not write {ws}'s inbox")));
    }
    let task = Raise {
        source: once.id.to_owned(),
        kind: TaskKind::Impl,
        title,
        automated: true,
    };

    if let Err(why) = raise(&ctx.env.meta(), ws, &[task], &SystemPace) {
        drop(writeln!(ctx.err, "{ws}: task not written: {why}"));
    }

    Ok(true)
}

/// Write the event and task, then drop the waits unless newer ones replaced them.
fn tell(ctx: &mut Ctx<'_>, end: &WaitEnd) -> Result<(), Failure> {
    let ws = end.ws.as_str();
    let summary = if end.met {
        "your wait is over"
    } else {
        "your wait can no longer end"
    };
    let body = end.prompt();
    let once = Once {
        id: &end.id,
        category: "wait",
        priority: 2,
        summary,
        body: &body,
        sender: ob_inbox::Sender::Watch.key(),
    };

    send(
        ctx,
        ws,
        &once,
        format!("continue after the wait: {}", end.why),
    )?;
    let judged = json!(end.waits);

    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;

        if record.get("waits") == Some(&judged) {
            record.shift_remove("waits");
            record.shift_remove("stranded");
        }

        Ok(())
    })
}

/// Set or drop the stranded mark of `ws`. A stranded workspace is not woken: only a person revives it.
fn mark_stranded(ctx: &mut Ctx<'_>, ws: &str, why: Option<&str>) -> Result<(), Failure> {
    let at = ob_time::iso_text(ctx.now_ms);

    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;

        match why {
            Some(why) => {
                record.insert("stranded".to_owned(), json!({ "at": at, "why": why }));
            }
            None => {
                record.shift_remove("stranded");
            }
        }

        Ok(())
    })
}

/// Whether anything was told. One workspace's failure never stops the rest.
pub(crate) fn tell_ends(
    ctx: &mut Ctx<'_>,
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
    items: &BlockReads,
) -> bool {
    let log = journal(ctx);
    let reads = wait_reads(
        ctx,
        waiting(state, &removing).flat_map(|(_ws, waits)| waits),
        items.clone(),
        false,
    );

    let holds_dead = next_major(ctx);
    let stranded = if holds_dead {
        stranding(state, &removing, &reads, ctx.now_ms)
    } else {
        Vec::new()
    };
    let marked = stranded.iter().fold(false, |acted, (ws, why)| {
        match mark_stranded(ctx, ws, why.as_deref()) {
            Ok(()) => true,
            Err(fault) => {
                drop(writeln!(ctx.err, "{ws}: wait failed: {}", said(fault)));
                acted
            }
        }
    });

    wait_ends(state, removing, &reads, ctx.now_ms)
        .iter()
        .filter(|end| end.met || !holds_dead)
        .fold(marked, |acted, end| {
            let ws = end.ws.as_str();

            match tell(ctx, end) {
                Ok(()) => {
                    log.note(&Note::done(("watch", "wait"), &end.why).ws(ws));
                    drop(writeln!(ctx.err, "{ws}: wait ended: {}", end.why));
                    true
                }
                Err(fault) => {
                    let why = format!("failed: {}", said(fault));
                    drop(writeln!(ctx.err, "{ws}: wait {why}"));
                    log.note(&Note::idle(("watch", "blockers"), &why).ws(ws));
                    acted
                }
            }
        })
}

/// Tell each workspace whose blocker went without merging. Whether anything was told.
pub(crate) fn tell_gone(
    ctx: &mut Ctx<'_>,
    state: &State,
    removing: impl Fn(&Workspace) -> bool,
) -> bool {
    // a dead trigger wakes nothing: the workspace is iceboxed
    if next_major(ctx) {
        return false;
    }
    let log = journal(ctx);

    gone_blocks(state, removing, ctx.now_ms).fold(false, |acted, gone| {
        let ws = gone.ws.as_str();
        let body = gone.prompt();
        let once = Once {
            id: &gone.id,
            category: "wait",
            priority: 2,
            summary: "your blocker can no longer merge",
            body: &body,
            sender: ob_inbox::Sender::Watch.key(),
        };

        match send(
            ctx,
            ws,
            &once,
            format!("continue without the blocker: {}", gone.why),
        ) {
            Ok(new) => {
                if new {
                    log.note(&Note::done(("watch", "wait"), &gone.why).ws(ws));
                }
                acted || new
            }
            Err(fault) => {
                let why = format!("failed: {}", said(fault));
                drop(writeln!(ctx.err, "{ws}: blocker event {why}"));
                log.note(&Note::idle(("watch", "blockers"), &why).ws(ws));
                acted
            }
        }
    })
}
