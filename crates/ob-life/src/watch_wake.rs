//! `watch wake <owner/repo#number>`: send a watched PR's workspace its task now, as a tick would, and mark the triggers fired.

use std::convert::Infallible;

use ob_fs::{LockPolicy, SystemPace, read_json, update_json};
use ob_gh::{PrListKind, bundle_file, context_dir, read_stored};
use ob_proto::state::{State, WatchEntry};
use ob_time::iso_text;
use ob_watch::{
    DigestSource, PrFacts, TaskLayer, Trigger, digest_of, find_watch_key, holds_watched_branch,
    manual_triggers, mark_fired, prompt_for, take_single_flight, wants_of, watch_key,
};

use crate::Ctx;
use crate::block::watch_enabled;
use crate::failure::Failure;
use crate::order::{is_removing, pid_alive};
use crate::watch_deliver::deliver;
use crate::watch_review::held_list;

/// `owner/name#number` as its parts.
fn parse_ref(text: &str) -> Option<(&str, u64)> {
    let (slug, number) = text.split_once('#')?;
    let (owner, name) = slug.split_once('/')?;
    let plain = |part: &str| {
        !part.is_empty() && !part.contains(|ch: char| ch == '/' || ch == '#' || ch.is_whitespace())
    };

    if !plain(owner) || !plain(name) || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    Some((slug, number.parse().ok()?))
}

/// `slug#pr`'s open row on the @prs list, matched without case.
fn open_row(ctx: &Ctx<'_>, slug: &str, pr: u64) -> Option<PrFacts> {
    held_list(ctx, PrListKind::Prs)?
        .rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<PrFacts>(row).ok())
        .find(|row| !row.merged && row.number == pr && row.repo.eq_ignore_ascii_case(slug))
}

/// Run `change` on `state.json` under its lock.
fn with_state_file<Out>(
    ctx: &Ctx<'_>,
    change: impl FnOnce(&mut State) -> Out,
) -> Result<Out, Failure> {
    let meta = ctx.env.meta();

    update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        State::default,
        |state: &mut State| Ok::<Out, Infallible>(change(state)),
    )
    .map_err(|fault| Failure::say(format!("state.json: {fault}")))
}

/// Why `entry`'s live workspace cannot take a wake now.
fn refusal(ctx: &Ctx<'_>, state: &State, entry: &WatchEntry) -> Option<String> {
    let ws = entry.ws.as_str();
    let workspace = state.workspaces.get(ws)?;

    if workspace.review.is_some() {
        return Some(format!(
            "{ws} is a review environment. The watch never sends it tasks"
        ));
    }
    if workspace.iceboxed.is_some() {
        return Some(format!("{ws} is iceboxed. Thaw it first"));
    }
    let record = serde_json::to_value(workspace).ok()?;

    if record
        .as_object()
        .is_some_and(|map| is_removing(map, ctx.now_ms))
    {
        return Some(format!(
            "{ws} is being removed. Wake it again once it is gone, and the watch recreates it"
        ));
    }
    if !holds_watched_branch(state, entry, &|_repo, _branch| Vec::new()) {
        return Some(format!(
            "{ws} moved off {}. The next watch tick stops watching this PR",
            entry.branch
        ));
    }
    let now = serde_json::Number::from(ctx.now_ms)
        .as_f64()
        .unwrap_or_default();
    let agent = ob_ws::agent_state(&ctx.env.meta(), ws, now, &|pid| pid_alive(u64::from(pid)));

    match agent.as_deref() {
        Some("empty" | "idle" | "done" | "end" | "login") => None,
        other => Some(format!(
            "{ws}'s agent is {}. Wake it once it stops",
            other.unwrap_or("in an unknown state")
        )),
    }
}

/// The task for `triggers`, with a digest of the held context bundle when it is of the head that fired and was read since the PR last changed.
fn task_for(
    ctx: &Ctx<'_>,
    triggers: &[Trigger],
    row: &PrFacts,
    layer: Option<&TaskLayer>,
) -> String {
    let meta = ctx.env.meta();
    let digest = row
        .head
        .as_deref()
        .and_then(|head| read_stored(&meta, &row.repo, row.number).map(|bundle| (head, bundle)))
        .filter(|(head, bundle)| {
            bundle.head_sha == *head
                && row
                    .updated_at
                    .as_deref()
                    .is_none_or(|updated| bundle.updated_at.as_str() >= updated)
        })
        .and_then(|(_, bundle)| {
            let file = context_dir(&meta).join(bundle_file(&row.repo, row.number));

            digest_of(
                DigestSource {
                    bundle: &bundle,
                    file: &file.to_string_lossy(),
                    age_ms: ctx.now_ms.saturating_sub(bundle.built_at),
                },
                wants_of(triggers),
            )
        });

    prompt_for(triggers, &row.url, digest.as_deref(), layer)
}

fn wake_watched(ctx: &mut Ctx<'_>, slug: &str, pr: u64, row: &PrFacts) -> Result<String, Failure> {
    let state: State = read_json(&ctx.env.meta().join("state.json"))
        .map_err(|fault| Failure::say(format!("state.json: {fault}")))?
        .unwrap_or_default();
    let key = find_watch_key(state.watching.as_ref(), slug, pr);
    let Some((key, entry)) = key.and_then(|key| {
        state
            .watching
            .as_ref()
            .and_then(|watching| watching.get(&key).cloned())
            .map(|entry| (key, entry))
    }) else {
        return Err(Failure::say(format!(
            "{} is not watched, so it has no workspace to wake",
            watch_key(slug, pr)
        )));
    };

    if let Some(why) = refusal(ctx, &state, &entry) {
        return Err(Failure::say(why));
    }
    let triggers = manual_triggers(row);
    let layer = state
        .workspaces
        .get(&entry.ws)
        .and_then(|workspace| workspace.repos.get(&entry.repo))
        .and_then(|claim| claim.branch.as_deref())
        .filter(|claimed| *claimed != entry.branch)
        .map(|_claimed| TaskLayer {
            repo: entry.repo.clone(),
            branch: entry.branch.clone(),
        });
    let prompt = task_for(ctx, &triggers, row, layer.as_ref());
    let causes = ob_watch::causes_of_triggers(&triggers, &entry.slug, entry.pr);
    let outcome = deliver(ctx, &entry, &prompt, &causes)?;
    let now_iso = iso_text(ctx.now_ms);

    with_state_file(ctx, |current| {
        if let Some(held) = current
            .watching
            .as_mut()
            .and_then(|watching| watching.get_mut(&key))
        {
            *held = mark_fired(held, &triggers, &now_iso);
        }
    })?;

    Ok(format!("{key}: {outcome}"))
}

/// `overbridge watch wake <owner/repo#number>`: needs the PR open on @prs, watch on and no tick running, so
/// no task is sent twice.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let ["wake", reference] = words else {
        return Err(Failure::Fallback);
    };
    let Some((slug, pr)) = parse_ref(reference) else {
        return Err(Failure::say(format!(
            "not a PR reference: {reference}. Pass owner/repo#number"
        )));
    };

    if !watch_enabled(ctx)? {
        return Err(Failure::say(
            "the watch is off (watch.enabled: false in the root config.yml)",
        ));
    }
    let Some(row) = open_row(ctx, slug, pr) else {
        return Err(Failure::say(format!(
            "{reference} is not open on the @prs list. Refresh it with r first"
        )));
    };
    let pid = u64::from(std::process::id());
    let taken = with_state_file(ctx, |state| take_single_flight(state, pid, pid_alive))?;

    if !taken {
        return Err(Failure::say(
            "a watch tick is running. Wake it again in a minute",
        ));
    }
    let woke = wake_watched(ctx, slug, pr, &row);

    with_state_file(ctx, |state| ob_watch::release_watch(state, pid))?;
    let line = woke?;

    writeln!(ctx.out, "{line}").map_err(|fault| Failure::say(fault.to_string()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::parse_ref;

    #[rstest]
    #[case("o/r#7", Some(("o/r", 7)))]
    #[case("o/r#", None)]
    #[case("o/r", None)]
    #[case("o#7", None)]
    #[case("o/r/x#7", None)]
    #[case("o /r#7", None)]
    #[case("o/r#7x", None)]
    fn a_reference_is_owner_name_hash_number(
        #[case] text: &str,
        #[case] want: Option<(&str, u64)>,
    ) {
        assert_eq!(parse_ref(text), want);
    }
}
