//! `watch effect blockers`: thaw each workspace whose PR blocker merged or changed, and surface each whose blocker closed (`runPrBlockers` of
//! the deleted `src/block-pr-run.ts`). Also drop each `blocked:` cleanup mark whose dependencies closed. One read per repo; one
//! workspace's failure never stops the rest.

use std::collections::{BTreeMap, BTreeSet};

use ob_gh::iso_text;
use ob_proto::state::{State, Workspace};
use ob_watch::{
    BlockEffect, BlockReads, BlockVerdict, MarkWait, block_actions, marks_waiting, pr_blocked,
    stale_marks,
};
use serde_json::{Value, json};

use crate::Ctx;
use crate::add::read_repos;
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
            .and_then(|spec| owner_repo(&spec.url))
    };

    marks_waiting(state, slug_of, gone)
}

/// Read what the blocked workspaces and marks wait on, one call per repo.
fn reads_of(
    ctx: &Ctx<'_>,
    state: &State,
    marks: &[MarkWait<'_>],
    gone: impl Fn(&Workspace) -> bool,
) -> BlockReads {
    let mut wanted: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();

    for (_ws, _blocked, on) in pr_blocked(state, gone) {
        wanted
            .entry(on.slug.to_lowercase())
            .or_default()
            .insert(on.pr);
    }

    for wait in marks {
        wanted
            .entry(wait.slug.clone())
            .or_default()
            .extend(&wait.numbers);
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
    let marks = waiting_marks(ctx, &state, gone);
    let reads = reads_of(ctx, &state, &marks, gone);

    for (ws, why) in stale_marks(&marks, &reads) {
        match drop_mark(ctx, &ws, &state) {
            Ok(true) => drop(writeln!(ctx.err, "{ws}: cleanup mark dropped: {why}")),
            Ok(false) => {}
            Err(fault) => drop(writeln!(
                ctx.err,
                "{ws}: cleanup mark check failed: {}",
                said(fault)
            )),
        }
    }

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

/// `owner/repo` of a GitHub remote url.
fn owner_repo(url: &str) -> Option<String> {
    // the userinfo may name the host too, so the first match need not be it
    url.match_indices("github.com")
        .find_map(|(at, host)| slug(url.get(at.saturating_add(host.len())..)?))
}

/// `owner/repo` of the part of a remote url after its host.
fn slug(path: &str) -> Option<String> {
    let path = path.strip_prefix([':', '/'])?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let plain =
        |text: &str| !text.is_empty() && !text.contains('/') && !text.contains(char::is_whitespace);

    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    #[rstest::rstest]
    #[case("git@github.com:o/r.git", Some("o/r"))]
    #[case("https://github.com@github.com/o/r.git", Some("o/r"))]
    #[case("https://github.com/o/r/", Some("o/r"))]
    #[case("https://github.com/o/r/extra", None)]
    #[case("https://example.com/o/r", None)]
    fn the_slug_is_the_github_owner_and_repo(#[case] url: &str, #[case] want: Option<&str>) {
        assert_eq!(super::owner_repo(url).as_deref(), want);
    }
}
