//! `watch effect blockers`: thaw each workspace whose PR blocker merged or changed, and surface each whose blocker closed (`runPrBlockers` of
//! the deleted `src/block-pr-run.ts`). One read per repo; one workspace's failure never stops the rest.

use std::collections::{BTreeMap, BTreeSet};

use ob_gh::iso_text;
use ob_proto::state::{State, Workspace};
use ob_watch::{BlockEffect, BlockReads, BlockVerdict, block_actions, pr_blocked};
use serde_json::{Value, json};

use crate::Ctx;
use crate::block::{read_prs, watch_enabled};
use crate::failure::Failure;
use crate::inbox_wake::tell_blocker;
use crate::order::is_removing;
use crate::state::{read_state_value, with_state, workspace};
use crate::watch_fault::said;

/// Whether `record` is being removed, as the tick counts it.
fn removing(now_ms: u64) -> impl Fn(&Workspace) -> bool + Copy {
    move |record| {
        serde_json::to_value(record)
            .ok()
            .and_then(|value| value.as_object().map(|map| is_removing(map, now_ms)))
            .unwrap_or(false)
    }
}

/// Record that `ws`'s blocker went without merging, once.
fn mark_gone(ctx: &mut Ctx<'_>, ws: &str, why: &str) -> Result<(), Failure> {
    let at = iso_text(ctx.now_ms);

    with_state(ctx, |_ctx, state| {
        let blocked = workspace(state, ws)?
            .get_mut("iceboxed")
            .and_then(Value::as_object_mut)
            .and_then(|ice| ice.get_mut("blocked"))
            .and_then(Value::as_object_mut);

        if let Some(blocked) = blocked.filter(|blocked| !blocked.contains_key("gone")) {
            blocked.insert("gone".to_owned(), json!({"at": at, "why": why}));
        }

        Ok(())
    })
}

/// Read the PRs the blocked workspaces wait on, one call per repo.
fn reads_of(ctx: &Ctx<'_>, state: &State, gone: impl Fn(&Workspace) -> bool) -> BlockReads {
    let mut wanted: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();

    for (_ws, _blocked, on) in pr_blocked(state, gone) {
        wanted
            .entry(on.slug.to_lowercase())
            .or_default()
            .insert(on.pr);
    }

    wanted
        .into_iter()
        .filter_map(|(slug, numbers)| {
            let numbers: Vec<u64> = numbers.into_iter().collect();
            let read = read_prs(ctx, &slug, &numbers)?;

            Some((slug, read.into_iter().collect()))
        })
        .collect()
}

/// One pass over every workspace blocked on a PR.
pub(crate) fn tick(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    if !watch_enabled(ctx)? {
        return Ok(());
    }
    let Some(root) = read_state_value(ctx)? else {
        return Ok(());
    };
    let state: State = serde_json::from_value(root)
        .map_err(|fault| Failure::say(format!("state.json: {fault}")))?;
    let gone = removing(ctx.now_ms);
    let reads = reads_of(ctx, &state, gone);

    for action in block_actions(&state, gone, &reads) {
        let ws = action.ws.as_str();
        let done = match &action.effect {
            BlockEffect::None => Ok(()),
            BlockEffect::Thaw(prompt) => {
                tell_blocker(ctx, ws, action.verdict == BlockVerdict::Merged, prompt)
            }
            BlockEffect::Gone(why) => mark_gone(ctx, ws, why),
        };

        match done {
            Ok(()) => {
                if let Some(line) = &action.log {
                    drop(writeln!(ctx.err, "{line}"));
                }
            }
            Err(fault) => {
                drop(writeln!(
                    ctx.err,
                    "{ws}: PR block check failed: {}",
                    said(fault)
                ));
            }
        }
    }

    Ok(())
}
