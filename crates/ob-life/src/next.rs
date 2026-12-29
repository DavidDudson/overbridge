//! `next`: go to the next tab that needs the user.
//!
//! That is the first after the current one (wrapping, current last) in the most urgent state any tab is in:
//! pending change proposals (even while the agent works), waiting for input, finished, then finished with
//! background work. The list is the sidebar's (`order.rs`).

use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;
use crate::opening::sidebar_pane;
use crate::order::{pid_alive, sidebar_tabs};
use crate::window::{self, Window};

/// A subagent marker older than this is a leak and no longer counts as running.
const SUBAGENT_MAX_MS: i128 = 6 * 3_600_000;

/// What a tab's agent is doing, as far as `next` tells the states apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Attention {
    Proposals,
    Waiting,
    Done,
    Background,
    Other,
}

/// The states that want the user, most urgent first.
const URGENCY: [Attention; 4] = [
    Attention::Proposals,
    Attention::Waiting,
    Attention::Done,
    Attention::Background,
];

/// How long a recorded state stays believable, in milliseconds; `end` never goes stale.
fn stale_ms(state: &str) -> Option<i128> {
    match state {
        "busy" => Some(600_000),
        "login" => Some(u64::MAX.into()),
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

/// The state in `agent/<tab>.json`: none if unreadable, unknown or stale; `done` reads `busy` during a subagent, else `bg` while its shell lives.
pub(crate) fn live_state(meta: &Path, tab: &str, now: i128) -> Option<&'static str> {
    let record = std::fs::read_to_string(meta.join("agent").join(format!("{tab}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())?;
    let state = *[
        "empty", "idle", "busy", "done", "bg", "waiting", "login", "end",
    ]
    .iter()
    .find(|known| Some(**known) == record.get("state").and_then(Value::as_str))?;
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
        return None;
    }

    Some(if state == "done" && subagents > 0 {
        "busy"
    } else if state == "done" && live_shells > 0 {
        "bg"
    } else {
        state
    })
}

fn agent_state(meta: &Path, tab: &str, now: i128) -> Attention {
    match live_state(meta, tab, now) {
        Some("waiting" | "login") => Attention::Waiting,
        Some("done") => Attention::Done,
        Some("bg") => Attention::Background,
        _ => Attention::Other,
    }
}

/// Every tab of the sidebar's list with what its agent is doing; a pending proposal outranks waiting.
pub(crate) fn attention_tabs(ctx: &Ctx<'_>) -> Result<Vec<(String, Attention)>, Failure> {
    let meta = ctx.env.meta();
    let now = i128::from(ctx.now_ms);

    Ok(sidebar_tabs(ctx, &ctx.mux.tabs())?
        .into_iter()
        .map(|tab| {
            let state = if has_pending_proposal(&meta, &tab) {
                Attention::Proposals
            } else {
                agent_state(&meta, &tab, now)
            };

            (tab, state)
        })
        .collect())
}

/// Whether the tab has a pending change proposal in `propose/<tab>.json`: only a well-formed one counts.
fn has_pending_proposal(meta: &Path, tab: &str) -> bool {
    count_proposals(meta, tab, &["pending"]) > 0
}

/// How many well-formed proposals of the tab's batch have one of `statuses`.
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
                [
                    "rules", "docs", "markdown", "comments", "code", "other", "reply",
                ]
                .contains(&kind)
            })
        && proposal
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| statuses.contains(&status))
}

/// The tab to go to: the first after `current` (wrapping) in the most urgent state any tab is in.
pub(crate) fn pick(tabs: &[(String, Attention)], current: Option<&str>) -> Option<String> {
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

/// Where to go when `removed` goes: `previous` if listed, else the next needing attention, else after `removed`, else before; None if empty.
pub(crate) fn landing_tab(
    list: &[(String, Attention)],
    removed: &str,
    previous: Option<&str>,
) -> Option<String> {
    let others: Vec<&String> = list
        .iter()
        .map(|(tab, _state)| tab)
        .filter(|tab| *tab != removed)
        .collect();

    if let Some(back) = previous.filter(|back| others.iter().any(|tab| *tab == back)) {
        return Some(back.to_owned());
    }
    let at = list.iter().position(|(tab, _state)| tab == removed);
    let neighbour = at.and_then(|index| {
        list.get(index.saturating_add(1))
            .or_else(|| index.checked_sub(1).and_then(|before| list.get(before)))
            .map(|(tab, _state)| tab.clone())
    });

    pick(list, Some(removed))
        .or(neighbour)
        .or_else(|| others.first().map(|tab| (*tab).clone()))
}

/// Arguments are ignored.
pub(crate) fn run(ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let window = window::of(ctx)?;
    let mut tabs = attention_tabs(ctx)?;
    let current = match &window {
        Window::Tabs => ctx.mux.current_tab(),
        Window::Gui(shown) => {
            tabs.retain(|(tab, _state)| window::is_workspace(tab));
            shown.clone()
        }
    };

    match pick(&tabs, current.as_deref()) {
        None => drop(writeln!(ctx.out, "nothing waiting")),
        Some(target) if matches!(window, Window::Gui(_)) => {
            window::ask(ctx, &target)?;
            drop(writeln!(ctx.out, "→ {target}"));
        }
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

    use super::{Attention, landing_tab, live_state, pick};

    #[test]
    fn a_finished_turn_with_a_running_subagent_is_busy() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent/w.sub")).expect("mkdir");
        std::fs::write(dir.path().join("agent/w.json"), r#"{"state":"done"}"#).expect("write");
        std::fs::write(dir.path().join("agent/w.sub/one"), "").expect("write");

        assert_eq!(live_state(dir.path(), "w", 0), Some("busy"));
    }

    fn tabs(states: &[(&str, Attention)]) -> Vec<(String, Attention)> {
        states
            .iter()
            .map(|(name, state)| ((*name).to_owned(), *state))
            .collect()
    }

    #[rstest]
    #[case::the_tab_it_came_from(&[("a", Attention::Waiting), ("b", Attention::Other), ("c", Attention::Other)], "b", Some("c"), Some("c"))]
    #[case::previous_gone_so_the_one_needing_attention(&[("a", Attention::Waiting), ("b", Attention::Other), ("c", Attention::Other)], "b", Some("zz"), Some("a"))]
    #[case::the_tab_after_it(&[("a", Attention::Other), ("b", Attention::Other), ("c", Attention::Other)], "b", None, Some("c"))]
    #[case::the_tab_before_it_when_last(&[("a", Attention::Other), ("b", Attention::Other)], "b", None, Some("a"))]
    #[case::nothing_left(&[("b", Attention::Other)], "b", None, None)]
    fn lands_where_the_user_is_least_surprised(
        #[case] states: &[(&str, Attention)],
        #[case] removed: &str,
        #[case] previous: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(
            landing_tab(&tabs(states), removed, previous).as_deref(),
            want
        );
    }

    #[rstest]
    #[case::proposals_before_waiting(&[("a", Attention::Waiting), ("b", Attention::Proposals)], None, Some("b"))]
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
