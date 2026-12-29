//! `armada blocked`: a workspace's agent says its item waits on another. The edge is recorded, the workspace
//! is frozen, and a later pass thaws it once the blocker allows.

use crate::journal;
use ob_armada::{Armada, Item, Limits, Stacking, block};
use ob_automation::Note;
use serde_json::json;

use super::{store, tick};
use crate::Ctx;
use crate::args::Parsed;
use crate::caller::current_caller;
use crate::failure::Failure;
use crate::icebox::{Freezing, Reclaim, freeze};
use crate::state::read_workspace;

const USAGE: &str = "usage: overbridge armada blocked --on <item> --why <text>";

/// The armada and item `ws` works on.
fn mine(ctx: &Ctx<'_>, ws: &str) -> Result<(Armada, Item), Failure> {
    for armada in store::all(ctx)? {
        let found = armada
            .items
            .iter()
            .find(|item| item.workspace.as_deref() == Some(ws) && !item.status.landed())
            .cloned();

        if let Some(item) = found {
            return Ok((armada, item));
        }
    }

    Err(Failure::say(format!("{ws} is not working an armada item")))
}

pub(super) fn run(ctx: &mut Ctx<'_>, parsed: &Parsed) -> Result<(), Failure> {
    let (Some(on), Some(why)) = (parsed.value("on"), parsed.value("why")) else {
        return Err(Failure::say(USAGE));
    };
    let ws = current_caller(ctx)?
        .ws
        .or_else(|| ctx.env.name.clone())
        .ok_or_else(|| Failure::say("run this from the workspace that is blocked"))?;
    let (armada, item) = mine(ctx, &ws)?;
    let (name, key) = (armada.name.clone(), item.key());
    let on = armada.key_of(on).ok_or_else(|| {
        Failure::say(format!(
            "{on} is not an item of armada {name}. Use `overbridge block` for work outside it"
        ))
    })?;
    let stacking = tick::stackings(ctx, &armada)?;
    let repo = |repo: &str| stacking.get(repo).copied().unwrap_or((Stacking::Off, 0));
    let record = read_workspace(ctx, &ws)?;
    let on_url = armada
        .items
        .iter()
        .find(|item| item.key() == on && item.id.parse::<u64>().is_ok())
        .and_then(|item| {
            let slug = tick::slug_of(ctx, &item.repo).ok()?;

            Some(format!("https://github.com/{slug}/issues/{}", item.id))
        });

    let ctx_now = ctx.now_ms;

    // recorded before the freeze, which closes the tab this runs in
    store::change(ctx, &name, |armada| {
        let limits = Limits {
            max_parallel: usize::MAX,
            open: usize::MAX,
            now_ms: ctx_now,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        block(armada, &key, &on, limits).map_err(|refused| Failure::say(refused.to_string()))?;
        if let Some(item) = armada.item_mut(&key) {
            item.why = Some(format!("blocked on {on}: {why}"));
        }

        Ok(())
    })?;
    let next = format!(
        "Armada {name}: you are blocked on {on} ({why}). You are thawed with the branch to rebase onto"
    );
    let frozen = freeze(
        ctx,
        &ws,
        &record,
        &Freezing {
            reason: "blocked",
            blocked: Some(json!({"armada": name, "item": key, "onItem": on, "onUrl": on_url})),
            next: &next,
            reclaim: Reclaim::default(),
            keeps_commits: false,
        },
    );
    let waits = format!("{key} waits on {on}");
    let path = match frozen {
        Ok(path) => {
            let note = Note::done(("armada", "freeze"), &waits).ws(&ws);
            journal(ctx).note(&note.target(&name));
            path
        }
        Err(fault) => {
            let note = Note::failed(("armada", "freeze"), &waits).ws(&ws);
            journal(ctx).note(&note.target(&name));
            store::change(ctx, &name, |armada| {
                if let Some(held) = armada.item_mut(&key) {
                    *held = item;
                }

                Ok(())
            })?;

            return Err(fault);
        }
    };

    drop(writeln!(
        ctx.out,
        "{key} waits on {on}. {ws} is iceboxed. The handoff is at {path}"
    ));

    Ok(())
}
