//! The agent state the hook records for a workspace, and whether it is at rest (`readAgentDetail` and `AT_REST` in
//! `src/agent-state.ts`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

/// A running-subagent marker older than this is a leak (`SUBAGENT_MAX_MS`).
const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

const AGENT_STATES: [&str; 7] = ["empty", "idle", "busy", "done", "bg", "waiting", "end"];

/// The states with no turn in progress; a workspace with none recorded is at rest too.
const AT_REST: [&str; 4] = ["empty", "idle", "done", "end"];

/// A recorded state older than this is dropped (`STALE_MS`): `busy` after 10 minutes, `end` never, the rest after a day.
fn stale_ms(state: &str) -> f64 {
    match state {
        "busy" => 600_000.0,
        "end" => f64::INFINITY,
        _ => 86_400_000.0,
    }
}

/// `<meta>/agent/<ws>.json` (`agentStatePath`).
#[must_use]
pub fn agent_state_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.json"))
}

/// Whether no turn is in progress in `state` (`AT_REST`): none recorded, or one of `empty`, `idle`, `done`, `end`.
#[must_use]
pub fn at_rest(state: Option<&str>) -> bool {
    state.is_none_or(|word| AT_REST.contains(&word))
}

/// Whether no turn is in progress, for work that waits for one to end.
///
/// A record too old to show still counts by its word, so a long idle agent is at rest and a stale `busy` is not; no record
/// at all means no turn ran.
#[must_use]
pub fn turn_over(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> bool {
    if let Some(state) = agent_state(meta, ws, now, alive) {
        return at_rest(Some(&state));
    }

    fs::read_to_string(agent_state_path(meta, ws)).map_or(true, |text| {
        serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|record| {
                record
                    .get("state")?
                    .as_str()
                    .map(|word| at_rest(Some(word)))
            })
            .unwrap_or(false)
    })
}

/// The modification time of `path` in epoch ms, as `statSync(..).mtimeMs`.
fn mtime_ms(path: &Path) -> Option<f64> {
    let since = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;

    Some(since.as_secs_f64() * 1000.0)
}

/// `runningSubagents`: the markers of `ws` younger than `SUBAGENT_MAX_MS`; a missing dir or unreadable marker counts none.
fn running_subagents(meta: &Path, ws: &str, now: f64) -> usize {
    let Ok(dir) = fs::read_dir(meta.join("agent").join(format!("{ws}.sub"))) else {
        return 0;
    };

    dir.filter_map(Result::ok)
        .filter(|entry| mtime_ms(&entry.path()).is_some_and(|ms| now - ms < SUBAGENT_MAX_MS))
        .count()
}

/// `readAgentDetail(ws)`: the recorded state and how many agents work behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDetail {
    pub state: String,
    /// Running subagents plus live background shells.
    pub agents: usize,
}

/// `readAgentDetail(ws)`: the recorded agent state and its agent count.
///
/// None when there is none, it is stale (`busy` stays alive while a subagent runs) or the file is unreadable. `done` reads as
/// `bg` while a subagent or a live background shell exists. `alive` answers for each `bg` pid; a pid that is not a whole
/// number in `1..=u32::MAX` counts as dead.
#[must_use]
pub fn agent_detail(
    meta: &Path,
    ws: &str,
    now: f64,
    alive: &dyn Fn(u32) -> bool,
) -> Option<AgentDetail> {
    let raw: Value =
        serde_json::from_str(&fs::read_to_string(agent_state_path(meta, ws)).ok()?).ok()?;
    let obj = raw.as_object()?;
    let known = AGENT_STATES
        .iter()
        .find(|name| obj.get("state").and_then(Value::as_str) == Some(**name))?;
    let subagents = running_subagents(meta, ws, now);
    let live_bg = obj.get("bg").and_then(Value::as_array).map_or(0, |pids| {
        pids.iter()
            .filter(|pid| {
                pid.as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .is_some_and(alive)
            })
            .count()
    });
    let at = obj
        .get("at")
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite());

    if let Some(at) = at
        && now - at > stale_ms(known)
        && !(*known == "busy" && subagents > 0)
    {
        return None;
    }
    let agents = subagents.saturating_add(live_bg);
    let state = if *known == "done" && subagents > 0 {
        "busy"
    } else if *known == "done" && live_bg > 0 {
        "bg"
    } else {
        known
    };

    Some(AgentDetail {
        state: state.to_owned(),
        agents,
    })
}

/// `readAgentDetail(ws)?.state`: the recorded agent state (see [`agent_detail`]).
#[must_use]
pub fn agent_state(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> Option<String> {
    agent_detail(meta, ws, now, alive).map(|detail| detail.state)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{agent_detail, agent_state, at_rest, stale_ms};

    #[rstest]
    #[case::long_idle(Some(r#"{"state":"done","at":1}"#), true)]
    #[case::stale_busy(Some(r#"{"state":"busy","at":1}"#), false)]
    #[case::fresh_busy(Some(r#"{"state":"busy","at":999999000}"#), false)]
    #[case::no_record(None, true)]
    #[case::corrupt(Some("x"), false)]
    fn a_turn_is_over_by_the_recorded_word_however_old(
        #[case] text: Option<&str>,
        #[case] want: bool,
    ) {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent")).expect("mkdir");
        if let Some(text) = text {
            std::fs::write(dir.path().join("agent/w.json"), text).expect("write");
        }

        assert_eq!(
            super::turn_over(dir.path(), "w", 1_000_000_000.0, &|_| true),
            want
        );
    }

    fn state_of(text: &str, now: f64, alive: bool) -> Option<String> {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent")).expect("mkdir");
        std::fs::write(dir.path().join("agent/w.json"), text).expect("write");

        agent_state(dir.path(), "w", now, &|_| alive)
    }

    #[rstest]
    #[case::fresh_busy(r#"{"state":"busy","at":999999000}"#, Some("busy"))]
    #[case::stale_busy(r#"{"state":"busy","at":999000000}"#, None)]
    #[case::idle_at_the_edge(r#"{"state":"idle","at":913600000}"#, Some("idle"))]
    #[case::idle_past_it(r#"{"state":"idle","at":913599999}"#, None)]
    #[case::end_never_stale(r#"{"state":"end","at":1}"#, Some("end"))]
    #[case::unknown_state(r#"{"state":"zzz"}"#, None)]
    #[case::corrupt("x", None)]
    fn a_state_is_dropped_once_stale(#[case] text: &str, #[case] want: Option<&str>) {
        assert_eq!(state_of(text, 1_000_000_000.0, true).as_deref(), want);
    }

    #[test]
    fn done_with_a_live_background_shell_reads_bg() {
        assert_eq!(
            state_of(r#"{"state":"done","bg":[42]}"#, 1.0, true).as_deref(),
            Some("bg")
        );
        assert_eq!(
            state_of(r#"{"state":"done","bg":[42]}"#, 1.0, false).as_deref(),
            Some("done")
        );
    }

    #[rstest]
    #[case::live_shell(true, 1, "bg")]
    #[case::dead_shell(false, 0, "done")]
    fn agents_count_live_background_shells(
        #[case] alive: bool,
        #[case] agents: usize,
        #[case] state: &str,
    ) {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent")).expect("mkdir");
        std::fs::write(
            dir.path().join("agent/w.json"),
            r#"{"state":"done","bg":[42]}"#,
        )
        .expect("write");

        let found = agent_detail(dir.path(), "w", 1.0, &|_| alive).expect("a state");

        assert_eq!((found.agents, found.state.as_str()), (agents, state));
    }

    #[test]
    fn done_with_a_running_subagent_reads_busy() {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent/w.sub")).expect("mkdir");
        std::fs::write(dir.path().join("agent/w.json"), r#"{"state":"done"}"#).expect("write");
        std::fs::write(dir.path().join("agent/w.sub/one"), "").expect("write");

        assert_eq!(
            agent_state(dir.path(), "w", 1.0, &|_| false).as_deref(),
            Some("busy")
        );
    }

    #[rstest]
    #[case(None, true)]
    #[case(Some("idle"), true)]
    #[case(Some("done"), true)]
    #[case(Some("busy"), false)]
    #[case(Some("bg"), false)]
    #[case(Some("waiting"), false)]
    fn rest_is_no_turn_in_progress(#[case] state: Option<&str>, #[case] want: bool) {
        assert_eq!(at_rest(state), want);
    }

    #[test]
    fn stale_ms_table() {
        assert_eq!(
            (stale_ms("busy"), stale_ms("idle"), stale_ms("end")),
            (600_000.0, 86_400_000.0, f64::INFINITY)
        );
    }
}
