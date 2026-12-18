//! `next`: go to the next tab that needs the user.
//!
//! The first tab after the current one (wrapping, the current one last) in the most urgent attention state any tab is in:
//! waiting for input, then finished, then finished with background work still running. A tab with a pending change
//! proposal counts as waiting. The list is the sidebar's (`order.rs`).

use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;
use crate::opening::sidebar_pane;
use crate::order::{pid_alive, sidebar_tabs};

/// A subagent marker older than this is a leak and no longer counts as running (`SUBAGENT_MAX_MS`).
const SUBAGENT_MAX_MS: i128 = 6 * 3_600_000;

/// What a tab's agent is doing, as far as `next` tells the states apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Attention {
    Waiting,
    Done,
    Background,
    Other,
}

/// The states that want the user, most urgent first (`ATTENTION`).
const URGENCY: [Attention; 3] = [Attention::Waiting, Attention::Done, Attention::Background];

/// How long a recorded state stays believable, in milliseconds (`STALE_MS`); `end` never goes stale.
fn stale_ms(state: &str) -> Option<i128> {
    match state {
        "busy" => Some(600_000),
        "empty" | "idle" | "done" | "bg" | "waiting" => Some(86_400_000),
        _ => None,
    }
}

fn epoch_ms(time: SystemTime) -> Option<i128> {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| i128::try_from(since.as_millis()).ok())
}

/// A recorded time in milliseconds; a fractional one is rounded.
fn recorded_ms(value: &Value) -> Option<i128> {
    value
        .as_i64()
        .map(i128::from)
        .or_else(|| value.as_u64().map(i128::from))
        .or_else(|| format!("{:.0}", value.as_f64()?).parse().ok())
}

/// How many subagents of `tab` run: one marker file each in `agent/<tab>.sub`, ignoring leaked ones.
fn running_subagents(meta: &Path, tab: &str, now: i128) -> usize {
    let Ok(markers) = std::fs::read_dir(meta.join("agent").join(format!("{tab}.sub"))) else {
        return 0;
    };

    markers
        .filter_map(Result::ok)
        .filter(|marker| {
            marker
                .metadata()
                .ok()
                .and_then(|facts| facts.modified().ok())
                .and_then(epoch_ms)
                .is_some_and(|started| now.saturating_sub(started) < SUBAGENT_MAX_MS)
        })
        .count()
}

/// The tab's state from `agent/<tab>.json` (`readAgentState`): none when unreadable, unknown or stale; `done` reads as
/// `bg` while a subagent or a background shell recorded with it lives.
fn agent_state(meta: &Path, tab: &str, now: i128) -> Attention {
    let Some(record) = std::fs::read_to_string(meta.join("agent").join(format!("{tab}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Attention::Other;
    };
    let Some(state) = record.get("state").and_then(Value::as_str) else {
        return Attention::Other;
    };

    if !["empty", "idle", "busy", "done", "bg", "waiting", "end"].contains(&state) {
        return Attention::Other;
    }
    let subagents = running_subagents(meta, tab, now);
    let live_shells = record
        .get("bg")
        .and_then(Value::as_array)
        .map_or(0, |pids| {
            pids.iter()
                .filter(|pid| pid.as_u64().is_some_and(pid_alive))
                .count()
        });
    let at = record.get("at").and_then(recorded_ms);
    let expired = at.is_some_and(|written| {
        stale_ms(state).is_some_and(|limit| now.saturating_sub(written) > limit)
            && !(state == "busy" && subagents > 0)
    });

    if expired {
        return Attention::Other;
    }

    match state {
        "waiting" => Attention::Waiting,
        "done" if subagents > 0 || live_shells > 0 => Attention::Background,
        "done" => Attention::Done,
        "bg" => Attention::Background,
        _ => Attention::Other,
    }
}

/// Whether the tab has a pending change proposal in `propose/<tab>.json` (`pendingProposals`): only a well-formed one counts.
fn has_pending_proposal(meta: &Path, tab: &str) -> bool {
    count_proposals(meta, tab, &["pending"]) > 0
}

/// How many well-formed proposals of the tab's batch have one of `statuses` (`openProposals` counts `pending` and `changed`).
pub(crate) fn count_proposals(meta: &Path, tab: &str, statuses: &[&str]) -> usize {
    let Some(batch) = std::fs::read_to_string(meta.join("propose").join(format!("{tab}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return 0;
    };

    if batch.get("v").and_then(Value::as_u64) != Some(1) {
        return 0;
    }

    batch
        .get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |all| {
            all.iter()
                .filter(|proposal| has_status(proposal, statuses))
                .count()
        })
}

fn has_status(proposal: &Value, statuses: &[&str]) -> bool {
    let text = |key: &str| proposal.get(key).is_some_and(Value::is_string);
    let number = |key: &str| proposal.get(key).is_some_and(Value::is_number);

    number("id")
        && number("rev")
        && ["dir", "file", "why", "diff"].iter().all(|key| text(key))
        && proposal
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|kind| {
                ["rules", "docs", "markdown", "comments", "code", "other"].contains(&kind)
            })
        && proposal
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| statuses.contains(&status))
}

/// The tab to go to: the first after `current` (wrapping) in the most urgent state any tab is in.
fn pick(tabs: &[(String, Attention)], current: Option<&str>) -> Option<String> {
    let start = current.and_then(|tab| tabs.iter().position(|(name, _)| name == tab));
    let ordered: Vec<&(String, Attention)> = start.map_or_else(
        || tabs.iter().collect(),
        |index| {
            tabs.iter()
                .skip(index.saturating_add(1))
                .chain(tabs.iter().take(index))
                .collect()
        },
    );

    URGENCY.iter().find_map(|wanted| {
        ordered
            .iter()
            .find(|(_, state)| state == wanted)
            .map(|(name, _)| name.clone())
    })
}

/// Where to go when `removed` goes away (`landingTab`): the next tab needing attention, else the tab after `removed`, else the one
/// before, else the first left. A `removed` that is not listed (an iceboxed workspace is not) has the first tab after it. None when nothing is left.
pub(crate) fn landing_tab(tabs: &[(String, Attention)], removed: &str) -> Option<String> {
    let at = tabs.iter().position(|(name, _state)| name == removed);
    let after = at.map_or(0, |index| index.saturating_add(1));
    let neighbour = tabs
        .get(after)
        .or_else(|| {
            at.filter(|index| *index > 0)
                .and_then(|index| tabs.get(index.saturating_sub(1)))
        })
        .map(|(name, _state)| name.clone());

    pick(tabs, Some(removed)).or(neighbour).or_else(|| {
        tabs.iter()
            .find(|(name, _state)| name != removed)
            .map(|(name, _state)| name.clone())
    })
}

/// The sidebar's tabs with what each one's agent is doing.
pub(crate) fn attention_tabs(ctx: &Ctx<'_>) -> Result<Vec<(String, Attention)>, Failure> {
    let meta = ctx.env.meta();
    let now = i128::from(ctx.now_ms);

    Ok(sidebar_tabs(ctx, &ctx.mux.tabs())?
        .into_iter()
        .map(|tab| {
            let state = if has_pending_proposal(&meta, &tab) {
                Attention::Waiting
            } else {
                agent_state(&meta, &tab, now)
            };

            (tab, state)
        })
        .collect())
}

/// Arguments are ignored.
pub(crate) fn run(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let tabs = attention_tabs(ctx)?;

    match pick(&tabs, ctx.mux.current_tab().as_deref()) {
        None => drop(writeln!(ctx.out, "nothing waiting")),
        Some(target) => {
            // the switch result is discarded: the target is printed even when the switch fails
            let pane = sidebar_pane(ctx, &target);
            drop(ctx.mux.go_to_tab(&target, pane.as_deref()));
            drop(writeln!(ctx.out, "→ {target}"));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Attention, pick};

    fn tabs(states: &[(&str, Attention)]) -> Vec<(String, Attention)> {
        states
            .iter()
            .map(|(name, state)| ((*name).to_owned(), *state))
            .collect()
    }

    #[rstest]
    #[case::waiting_before_done(&[("a", Attention::Done), ("b", Attention::Waiting)], None, Some("b"))]
    #[case::done_before_background(&[("a", Attention::Background), ("b", Attention::Done)], None, Some("b"))]
    #[case::after_the_current_one(&[("a", Attention::Waiting), ("b", Attention::Other), ("c", Attention::Waiting)], Some("a"), Some("c"))]
    #[case::wraps(&[("a", Attention::Waiting), ("b", Attention::Other), ("c", Attention::Waiting)], Some("c"), Some("a"))]
    #[case::the_current_tab_only_when_alone(&[("a", Attention::Waiting)], Some("a"), None)]
    #[case::nothing(&[("a", Attention::Other)], Some("a"), None)]
    #[case::unknown_current_reads_the_whole_list(&[("a", Attention::Done)], Some("zz"), Some("a"))]
    fn picks_the_most_urgent_tab_after_the_current_one(
        #[case] states: &[(&str, Attention)],
        #[case] current: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(pick(&tabs(states), current).as_deref(), want);
    }
}
