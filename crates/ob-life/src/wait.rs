//! `overbridge wait <name> --until <condition>... [--pause]`: register what a workspace waits for. The watch
//! tick (`watch_waits`) writes one inbox event when a condition is met or can no longer be.

use std::collections::BTreeMap;

use ob_proto::state::Wait;
use ob_watch::{
    BlockReads, Runs, WAIT_FORMS, WaitReads, WaitVerdict, describe_wait, parse_wait, run_key,
    wait_verdict,
};
use serde_json::json;

use crate::args::parse;
use crate::block::{read_prs, watch_enabled};
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::layout::ORCHESTRATION;
use crate::order::is_removing;
use crate::state::{held_phrase, read_workspace, require_ws, with_state, workspace};
use crate::wait_reads::wait_reads;
use crate::{Ctx, next_major};

const USAGE: &str =
    "usage: overbridge wait <name> --until <condition> [--until <condition>...] [--pause]";

/// Read every PR the waits name, live: a person or agent is waiting for the answer.
fn live_reads(ctx: &Ctx<'_>, waits: &[Wait]) -> BlockReads {
    let wanted = waits
        .iter()
        .filter_map(|wait| wait.slug.as_ref().zip(wait.number));
    let by_slug = wanted.fold(
        BTreeMap::<String, Vec<u64>>::new(),
        |mut by_slug, (slug, number)| {
            by_slug.entry(slug.to_lowercase()).or_default().push(number);
            by_slug
        },
    );

    by_slug
        .into_iter()
        .filter_map(|(slug, numbers)| {
            let read = read_prs(ctx, &slug, &numbers, true)?;

            Some((slug, read.into_iter().collect()))
        })
        .collect()
}

/// Why one of `waits` must not be left waiting.
fn met_already(ctx: &Ctx<'_>, waits: &[Wait], reads: &WaitReads) -> Option<String> {
    waits
        .iter()
        .find_map(|wait| match wait_verdict(wait, reads, ctx.now_ms) {
            WaitVerdict::Pending => None,
            WaitVerdict::Unread => Some(format!(
                "could not read GitHub to check the wait for {}. Try again",
                describe_wait(wait)
            )),
            WaitVerdict::Met(why) => Some(format!("nothing to wait for: {why}")),
            WaitVerdict::Gone(why) => Some(format!("it can never happen: {why}")),
        })
}

/// The runs that had already finished, which the waits do not count: the agent may have waited for one of them.
fn finished_already(waits: &[Wait], reads: &WaitReads) -> String {
    waits
        .iter()
        .filter_map(|wait| {
            let Runs::Finished(runs) = reads.runs.get(&run_key(wait)?)? else {
                return None;
            };
            let run = runs.iter().max_by_key(|run| run.at)?;

            Some(format!(
                ". A run of {} already finished at {}: {} ({}). This waits for the next one",
                wait.workflow.as_deref()?,
                ob_time::iso_text(run.at),
                run.conclusion,
                run.url
            ))
        })
        .collect()
}

/// Set or, with none, drop the waits of `ws`.
fn store(ctx: &mut Ctx<'_>, ws: &str, waits: Option<&[Wait]>) -> Result<(), Failure> {
    let waits = waits.map(|waits| json!(waits));

    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;

        record.shift_remove("stranded");
        match waits {
            Some(waits) => {
                record.insert("waits".to_owned(), waits);
            }
            None => {
                record.shift_remove("waits");
            }
        }

        Ok(())
    })
}

/// `overbridge wait`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["until"], &["icebox", "pause"])?;
    if parsed.flag("icebox") && next_major(ctx) {
        return Err(Failure::say("`wait --icebox` is now `wait --pause`"));
    }
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;
    let caller = current_caller(ctx)?;

    if caller.agent && caller.ws.as_deref() != Some(ws.as_str()) && !caller.is_orchestrator() {
        return Err(Failure::say(
            "an agent can register waits only for its own workspace",
        ));
    }
    if ORCHESTRATION.contains(&ws.as_str()) {
        return Err(Failure::say("an orchestration tab cannot wait"));
    }
    let waits = parsed
        .all("until")
        .iter()
        .flat_map(|value| value.split(','))
        .map(|text| {
            parse_wait(text.trim(), ctx.now_ms).ok_or_else(|| {
                Failure::say(format!(
                    "not a condition: '{text}'. Pass one of {WAIT_FORMS}"
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    if waits.is_empty() {
        return Err(Failure::say(USAGE));
    }
    if !watch_enabled(ctx)? {
        return Err(Failure::say(
            "the watch is off (`watch.enabled` in the root config.yml), so nothing would check the condition. Turn it on, or wait by hand",
        ));
    }
    let record = read_workspace(ctx, &ws)?;

    if record.contains_key("iceboxed") {
        let held = held_phrase(&ctx.env.meta(), &record);

        return Err(Failure::say(format!("{ws} is already {held}")));
    }
    if is_removing(&record, ctx.now_ms) {
        return Err(Failure::say(format!("{ws} is being removed")));
    }
    let reads = wait_reads(ctx, waits.iter(), live_reads(ctx, &waits), true);

    if let Some(why) = met_already(ctx, &waits, &reads) {
        return Err(Failure::say(why));
    }
    let named = waits
        .iter()
        .map(describe_wait)
        .collect::<Vec<_>>()
        .join("; or ");

    let finished = finished_already(&waits, &reads);

    // stored first: freezing closes the tab of the agent that may be running this
    store(ctx, &ws, Some(&waits))?;

    let pauses = parsed.flag("pause");
    if !(pauses || parsed.flag("icebox")) {
        drop(writeln!(
            ctx.out,
            "{ws} waits for {named}. An inbox event says when{finished}"
        ));

        return Ok(());
    }
    let next = format!(
        "You waited for {named}. An inbox event says what happened. If you were thawed by hand, check it yourself. Then continue{finished}"
    );
    let frozen = freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: "blocked",
            blocked: None,
            next: &next,
            reclaim: Reclaim::default(),
            keeps_commits: false,
        },
    );
    let path = match frozen {
        Ok(path) => path,
        Err(fault) => {
            let iceboxed = read_workspace(ctx, &ws)?.contains_key("iceboxed");

            if !iceboxed {
                store(ctx, &ws, None)?;
            }

            return Err(fault);
        }
    };

    drop(writeln!(
        ctx.out,
        "{} {ws} until {named}. The handoff is at {path}{finished}",
        if pauses { "paused" } else { "iceboxed" }
    ));

    Ok(())
}
