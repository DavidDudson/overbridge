//! `watch effect blockers`: thaw each workspace whose PR blocker merged or changed, surface each whose blocker
//! closed, and drop `blocked:` cleanup marks whose dependencies closed.
//!
//! One read per repo; one workspace's failure never stops the rest.

use crate::journal;
use ob_automation::Note;
use ob_gh::LightError;
use std::collections::{BTreeMap, BTreeSet};

use ob_ids::GithubRepo;
use ob_proto::state::{State, Workspace};
use ob_time::iso_text;
use ob_watch::{
    BlockEffect, BlockReads, BlockVerdict, MarkWait, RepoReads, block_actions, marks_waiting,
    pr_blocked, stale_marks, waiting,
};
use serde_json::{Value, json};

use crate::Ctx;
use crate::add::read_repos;
use crate::block::{try_read_prs, watch_enabled};
use crate::failure::Failure;
use crate::inbox_wake::tell_blocker;
use crate::order::is_removing;
use crate::state::{read_state_value, with_state, workspace};
use crate::watch_fault::said;
use crate::watch_unreadable::tell_unreadable;
use crate::watch_waits::{tell_ends, tell_gone};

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

/// Drop the cleanup mark of `ws`, unless a newer one replaced the one that was read.
fn drop_mark(ctx: &mut Ctx<'_>, ws: &str, read: &State) -> Result<bool, Failure> {
    let Some(seen) = read
        .workspaces
        .get(ws)
        .and_then(|record| record.cleanup.as_ref())
    else {
        return Ok(false);
    };

    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;
        let same = record.get("cleanup").is_some_and(|mark| {
            mark.get("at").and_then(Value::as_str) == Some(seen.at.as_str())
                && mark.get("reason").and_then(Value::as_str) == Some(seen.reason.as_str())
        });

        if same {
            record.shift_remove("cleanup");
        }

        Ok(same)
    })
}

/// The workspaces whose `blocked:` mark can be re-checked; none when the repos cannot be read.
fn waiting_marks<'state>(
    ctx: &Ctx<'_>,
    state: &'state State,
    gone: impl Fn(&Workspace) -> bool,
) -> Vec<MarkWait<'state>> {
    let Ok(specs) = read_repos(&ctx.env.root) else {
        return Vec::new();
    };
    let slug_of = |repo: &str| {
        specs
            .iter()
            .find(|spec| spec.name == repo)
            .and_then(|spec| {
                spec.url
                    .parse::<GithubRepo>()
                    .ok()
                    .map(|repo| repo.to_string())
            })
    };

    marks_waiting(state, slug_of, gone)
}

/// Read what the blocked workspaces, waits and marks wait on, one call per repo, and which repos could be read.
fn reads_of(
    ctx: &Ctx<'_>,
    state: &State,
    marks: &[MarkWait<'_>],
    gone: impl Fn(&Workspace) -> bool + Copy,
) -> (BlockReads, RepoReads) {
    let mut wanted: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();

    for (_ws, _blocked, on) in pr_blocked(state, gone) {
        wanted
            .entry(on.slug.to_lowercase())
            .or_default()
            .insert(on.pr);
    }

    for (slug, number) in waiting(state, gone)
        .flat_map(|(_ws, waits)| waits)
        .filter_map(|wait| wait.slug.as_ref().zip(wait.number))
    {
        wanted
            .entry(slug.to_lowercase())
            .or_default()
            .insert(number);
    }

    for wait in marks {
        wanted
            .entry(wait.slug.clone())
            .or_default()
            .extend(&wait.numbers);
    }

    let mut repos = RepoReads::default();
    let mut items = BlockReads::new();

    for (slug, numbers) in wanted {
        let numbers: Vec<u64> = numbers.into_iter().collect();

        match try_read_prs(ctx, &slug, &numbers, false) {
            Ok(read) => {
                repos.read.insert(slug.clone());
                items.insert(slug, read.into_iter().collect());
            }
            Err(LightError::RepoNotFound(_)) => {
                repos.missing.insert(slug);
            }
            Err(_) => {}
        }
    }

    (items, repos)
}

/// Tell `ws` what became of its blocker; what to record, when it was not told before.
fn thaw(
    ctx: &Ctx<'_>,
    ws: &str,
    verdict: BlockVerdict,
    prompt: &str,
) -> Result<Option<(&'static str, &'static str)>, Failure> {
    let merged = verdict == BlockVerdict::Merged;
    let why = if merged {
        "its blocker merged"
    } else {
        "its blocker broke"
    };

    Ok(tell_blocker(ctx, ws, merged, prompt)?.then_some(("thaw", why)))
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
    let marks = waiting_marks(ctx, &state, gone);
    let (reads, repos) = reads_of(ctx, &state, &marks, gone);

    let log = journal(ctx);
    let mut acted = tell_ends(ctx, &state, gone, &reads);
    acted |= tell_gone(ctx, &state, gone);
    // a wait that ended just now holds nothing up
    let ended = if acted {
        read_state_value(ctx)?
    } else {
        None
    };
    let left: Option<State> = ended
        .map(serde_json::from_value)
        .transpose()
        .map_err(|fault| Failure::say(format!("state.json: {fault}")))?;
    acted |= tell_unreadable(ctx, left.as_ref().unwrap_or(&state), gone, &repos);

    for (ws, why) in stale_marks(&marks, &reads) {
        match drop_mark(ctx, &ws, &state) {
            Ok(true) => {
                drop(writeln!(ctx.err, "{ws}: cleanup mark dropped: {why}"));
                log.note(&Note::done(("watch", "drop-mark"), &why).ws(&ws));
                acted = true;
            }
            Ok(false) => {}
            Err(fault) => {
                let why = format!("failed: {}", said(fault));
                drop(writeln!(ctx.err, "{ws}: cleanup mark check {why}"));
                log.note(&Note::idle(("watch", "drop-mark"), &why).ws(&ws));
            }
        }
    }

    for action in block_actions(&state, gone, &reads) {
        let ws = action.ws.as_str();
        let done = match &action.effect {
            BlockEffect::None => Ok(None),
            BlockEffect::Thaw(prompt) => thaw(ctx, ws, action.verdict, prompt),
            BlockEffect::Gone(why) => {
                mark_gone(ctx, ws, why).map(|()| Some(("blocker-gone", why.as_str())))
            }
        };

        match done {
            Ok(noted) => {
                if let Some((what, why)) = noted {
                    log.note(&Note::done(("watch", what), why).ws(ws));
                    acted = true;
                }
                if let Some(line) = &action.log {
                    drop(writeln!(ctx.err, "{line}"));
                }
            }
            Err(fault) => {
                let why = format!("failed: {}", said(fault));
                drop(writeln!(ctx.err, "{ws}: PR block check {why}"));
                log.note(&Note::idle(("watch", "blockers"), &why).ws(ws));
            }
        }
    }
    if !acted {
        log.note(&Note::idle(("watch", "blockers"), "no blocker to act on"));
    }

    Ok(())
}
