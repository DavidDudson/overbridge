//! `watch effect pre`: the check wake tick. A workspace that queued checks and ended its turn gets their results typed in once they
//! finish (after an inbox event records them), is thawed with them when it was frozen to wait, or is frozen when it idles with checks pending.
//! The rules are in `ob_checkq::wake_rules`; this is the world they act on.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::Path;

use ob_checkq::hold::{Who, holder_for};
use ob_checkq::ticket::{Hold, QueueOverrides, Ticket, read_tickets, split_queue};
use ob_checkq::wake::{self, Batch, Check};
use ob_checkq::wake_rules::{
    Facts, Step, event_id, pending_entries, prompt, ready_batches, report, report_name, step,
    sweep_lost, without_delivered,
};
use ob_work::{CheckResultEvent, Delivery, delivery_of, mark_delivery, store_check_result};
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::layout::ORCHESTRATION;
use crate::order::{is_removing, pid_alive};
use crate::state::{read_state_value, workspaces_of};
use crate::thaw::thaw;
use crate::watch_deliver::deliver_to;
use crate::watch_fault::said;
use crate::watch_local_review::agent_at;

type Record = Map<String, Value>;

/// Typing stops after this many refusals or this long since the batch finished: the event then waits in the inbox.
const GIVE_UP_ATTEMPTS: u64 = 8;
const GIVE_UP_AFTER_MS: u64 = 60 * 60_000;
const REFUSED_RETRY_MS: u64 = 30_000;
const REFUSED_RETRY_MAX_MS: u64 = 15 * 60_000;

/// What a tick did, by workspace.
#[derive(Default)]
struct Done {
    delivered: Vec<String>,
    thawed: Vec<String>,
}

fn now_i64(ctx: &Ctx<'_>) -> i64 {
    i64::try_from(ctx.now_ms).unwrap_or(i64::MAX)
}

fn log(ctx: &mut Ctx<'_>, line: &str) {
    drop(writeln!(ctx.err, "{line}"));
}

fn live_tickets(meta: &Path) -> Vec<Ticket> {
    let dir = meta.join("check-queue");

    split_queue(read_tickets(&dir, &QueueOverrides::new()), |pid| {
        u64::try_from(pid).is_ok_and(pid_alive)
    })
    .0
}

/// `liveHolder`: a live detached run of `check` holds it.
fn is_live(live: &[Ticket], ws: &str, check: &Check) -> bool {
    let who = Who {
        ws,
        repo: &check.repo,
        command: &check.command,
    };
    let hold = Hold {
        stamp: check.stamp.clone(),
        pass_dir: check.pass_dir.clone(),
    };

    holder_for(live, who, &hold).is_some()
}

fn present(record: &Record, key: &str) -> bool {
    record.get(key).is_some_and(|value| !value.is_null())
}

/// `hasAgentPane`: true outside a session, else `ws` has a tab with a live `<ws> · claude` pane.
fn has_agent_pane(ctx: &Ctx<'_>, ws: &str) -> bool {
    if !ctx.mux.in_session() {
        return true;
    }
    let title = format!("{ws} · claude");

    ctx.mux.tabs().iter().any(|tab| tab == ws)
        && ctx
            .mux
            .list_panes()
            .iter()
            .any(|pane| !pane.exited && pane.tab == ws && pane.title == title)
}

struct Settings {
    enabled: bool,
    icebox_after_minutes: i64,
}

fn settings(ctx: &Ctx<'_>) -> Result<Settings, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|error| Failure::say(error.to_string()))?;
    let root = layers.to_json();
    let wake = root.get("checkWake").unwrap_or(&Value::Null);

    Ok(Settings {
        enabled: wake.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        icebox_after_minutes: wake
            .get("iceboxAfterMinutes")
            .and_then(Value::as_i64)
            .unwrap_or(10),
    })
}

/// What the workspace's queued checks call for now.
fn step_for(
    ctx: &Ctx<'_>,
    ws: &str,
    record: &Record,
    file: &wake::Pending,
    icebox_after_minutes: i64,
) -> Step {
    let iceboxed = record.get("iceboxed").filter(|mark| !mark.is_null());
    let for_checks = iceboxed
        .and_then(|mark| mark.get("reason"))
        .and_then(Value::as_str)
        == Some("check-wait");
    let now = serde_json::Number::from(ctx.now_ms)
        .as_f64()
        .unwrap_or_default();
    let state = ob_ws::agent_state(&ctx.env.meta(), ws, now, &|pid| pid_alive(u64::from(pid)));
    let resting = state.is_some() && ob_ws::at_rest(state.as_deref());
    let pane_open = iceboxed.is_none() && has_agent_pane(ctx, ws);
    let at = agent_at(ctx, ws).and_then(|at| i64::try_from(at).ok());

    step(&Facts {
        ready: !ready_batches(file).is_empty(),
        pending: !pending_entries(file).is_empty(),
        iceboxed_for_checks: for_checks,
        iceboxed_otherwise: iceboxed.is_some() && !for_checks,
        ordinary: !present(record, "review")
            && !present(record, "admin")
            && !ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws),
        focused: ctx.mux.in_session() && ctx.mux.current_tab().as_deref() == Some(ws),
        agent_busy: pane_open && state.is_some() && !resting,
        resting_ms: at
            .filter(|_| resting)
            .map(|at| now_i64(ctx).saturating_sub(at)),
        icebox_after_minutes,
    })
}

/// `writeWakeReport`: the results of `batches` in a private file of the workspace's tmp folder; its path.
fn write_report(ctx: &Ctx<'_>, ws: &str, batches: &[Batch]) -> Result<String, Failure> {
    let dir = ctx
        .env
        .root
        .join(".overbridge/tmp")
        .join(ws)
        .join("check-wake");
    let plain = |fault: std::io::Error| Failure::say(fault.to_string());

    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(plain)?;
    let kind = fs::symlink_metadata(&dir).map_err(plain)?;

    if kind.file_type().is_symlink() || !kind.is_dir() {
        return Err(Failure::say(format!(
            "{} is not a plain folder, so the check results are not written there; remove it and the next tick writes them",
            dir.display()
        )));
    }
    let file = dir.join(report_name(batches));

    drop(fs::remove_file(&file));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .map_err(plain)?;

    writeln!(out, "{}", report(batches)).map_err(plain)?;

    Ok(file.display().to_string())
}

fn drop_delivered(meta: &Path, ws: &str, ready: &[Batch]) {
    let _kept = wake::update(meta, ws, |file| without_delivered(file, ready));
}

/// Writes the results out, stores the event and types it; fails when any of that does, the event kept either way.
fn type_results(ctx: &mut Ctx<'_>, ws: &str, ready: &[Batch], id: &str) -> Result<(), Failure> {
    let written = write_report(ctx, ws, ready);
    let body = report(ready);
    let line = ob_checkq::wake_rules::summary(ready);
    let event = CheckResultEvent {
        id,
        at_ms: ctx.now_ms,
        summary: &line,
        body: &body,
        report_path: written.as_deref().ok(),
    };

    // not typed unless the event is stored: a delivery with no durable record can neither back off nor be read later
    if !store_check_result(&ctx.env.meta(), ws, &event) {
        return Err(Failure::say("the inbox is locked"));
    }
    let path = written?;
    let said = deliver_to(ctx, ws, &prompt(ready, &path))?;

    log(ctx, &said);

    Ok(())
}

/// The batches being typed into a workspace, with the id of their inbox event.
#[derive(Clone, Copy)]
struct Delivering<'a> {
    ws: &'a str,
    ready: &'a [Batch],
    id: &'a str,
}

/// A refused delivery: back off on disk, or stop typing past the give-up limits. The refusal count.
fn note_refusal(
    ctx: &mut Ctx<'_>,
    delivering: &Delivering<'_>,
    known: Option<Delivery>,
    cause: &str,
) -> u64 {
    let Delivering { ws, ready, id } = *delivering;
    let now = ctx.now_ms;
    let attempts = known
        .and_then(|each| each.attempts)
        .unwrap_or(0)
        .saturating_add(1);
    let first = known.and_then(|each| each.at_ms).unwrap_or(now);
    let gave_up = attempts >= GIVE_UP_ATTEMPTS || now.saturating_sub(first) >= GIVE_UP_AFTER_MS;
    let shift = u32::try_from(attempts.saturating_sub(1))
        .unwrap_or(u32::MAX)
        .min(20);
    let wait = REFUSED_RETRY_MS
        .saturating_mul(1_u64 << shift)
        .min(REFUSED_RETRY_MAX_MS);
    let meta = ctx.env.meta();
    let stored = mark_delivery(&meta, ws, id, |each| {
        if gave_up {
            Delivery {
                attempts: Some(attempts),
                gave_up_at_ms: Some(now),
                ..each
            }
        } else {
            Delivery {
                attempts: Some(attempts),
                retry_at_ms: Some(now.saturating_add(wait)),
                ..each
            }
        }
    });

    if gave_up && stored {
        drop_delivered(&meta, ws, ready);
        log(
            ctx,
            &format!(
                "check wake for {ws}: gave up typing the results after {attempts} refusals ({cause}); they wait in its inbox"
            ),
        );
    }

    attempts
}

fn deliver_ready(
    ctx: &mut Ctx<'_>,
    ws: &str,
    ready: &[Batch],
    done: &mut Done,
) -> Result<(), Failure> {
    let meta = ctx.env.meta();
    let id = event_id(ready);
    let known = delivery_of(&meta, ws, &id);

    // given up, or read through `inbox read` meanwhile: typing it now would hand over the same results twice
    if known.is_some_and(|each| each.gave_up_at_ms.is_some() || each.read_at_ms.is_some()) {
        drop_delivered(&meta, ws, ready);

        return Ok(());
    }

    if known
        .and_then(|each| each.retry_at_ms)
        .is_some_and(|retry| ctx.now_ms < retry)
    {
        return Ok(());
    }

    if let Err(fault) = type_results(ctx, ws, ready, &id) {
        let cause = said(fault).to_string();

        // one error per streak: the same refusal every tick buried the error log
        if note_refusal(ctx, &Delivering { ws, ready, id: &id }, known, &cause) == 1 {
            return Err(Failure::say(cause));
        }

        return Ok(());
    }
    let now = ctx.now_ms;
    let _read = mark_delivery(&meta, ws, &id, |each| Delivery {
        read_at_ms: Some(now),
        ..each
    });

    drop_delivered(&meta, ws, ready);
    done.delivered.push(ws.to_owned());

    Ok(())
}

fn wake_one(
    ctx: &mut Ctx<'_>,
    ws: &str,
    icebox_after_minutes: i64,
    done: &mut Done,
) -> Result<(), Failure> {
    let meta = ctx.env.meta();
    let root = read_state_value(ctx)?;
    let record = match &root {
        Some(root) => workspaces_of(root)?
            .get(ws)
            .and_then(Value::as_object)
            .filter(|record| !is_removing(record, ctx.now_ms))
            .cloned(),
        None => None,
    };
    let Some(record) = record else {
        let queued = pending_entries(&wake::read(&meta, ws)).len();

        log(
            ctx,
            &format!(
                "check wake for {ws}: dropped {queued} queued checks and their results: it is no longer a workspace"
            ),
        );
        wake::drop_file(&meta, ws);

        return Ok(());
    };
    let now = now_i64(ctx);
    let live = live_tickets(&meta);

    let _swept = wake::update(&meta, ws, |file| {
        sweep_lost(file, |check| is_live(&live, ws, check), now)
    });
    let file = wake::read(&meta, ws);
    let ready = ready_batches(&file);
    let next = step_for(ctx, ws, &record, &file, icebox_after_minutes);

    if next != Step::Deliver && !ready.is_empty() {
        // the agent is busy or away: a refusal streak ends, so the next delivery is tried at once
        let _cleared = mark_delivery(&meta, ws, &event_id(&ready), |each| Delivery {
            retry_at_ms: None,
            ..each
        });
    }

    match next {
        Step::Deliver => deliver_ready(ctx, ws, &ready, done),
        Step::Thaw => {
            // outside the multiplexer a thaw clears `iceboxed` but opens no tab, so the results would reach no one
            if !ctx.mux.in_session() {
                return Ok(());
            }
            let path = write_report(ctx, ws, &ready)?;

            thaw(ctx, ws, &record, Some(&prompt(&ready, &path)))?;
            drop_delivered(&meta, ws, &ready);
            done.thawed.push(ws.to_owned());

            Ok(())
        }
        Step::Icebox => {
            let waiting: Vec<String> = pending_entries(&file)
                .iter()
                .map(|entry| format!("{}: {}", entry.check.repo, entry.check.command))
                .collect();
            let note = format!(
                "its queued checks are still waiting ({}); overbridge thaws it with their results when they end",
                waiting.join("; ")
            );
            let how = Freezing {
                reason: "check-wait",
                blocked: None,
                next: &note,
                reclaim: Reclaim::default(),
                keeps_commits: false,
            };

            freeze(ctx, ws, &record, &how)?;

            Ok(())
        }
        Step::Wait => Ok(()),
    }
}

/// The tick: `{"woken": [...]}`, the workspaces it typed into or thawed.
pub(crate) fn tick(ctx: &mut Ctx<'_>) -> Result<Value, Failure> {
    let config = settings(ctx)?;
    let mut done = Done::default();

    if config.enabled {
        for ws in wake::workspaces(&ctx.env.meta()) {
            if let Err(fault) = wake_one(ctx, &ws, config.icebox_after_minutes, &mut done) {
                let why = said(fault);

                log(ctx, &format!("check wake for {ws}: {why}"));
            }
        }
    }
    let woken: Vec<&String> = done.delivered.iter().chain(&done.thawed).collect();

    Ok(json!({ "woken": woken }))
}
