use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rustix::io::Errno;
use rustix::process::{Pid, WaitId, WaitIdOptions, test_kill_process, waitid};
use serde_json::Value;

/// A running-subagent marker older than this is a leak.
const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

const AGENT_STATES: [&str; 8] = [
    "empty", "idle", "busy", "done", "bg", "waiting", "login", "end",
];

const AT_REST: [&str; 5] = ["empty", "idle", "done", "login", "end"];

/// A recorded state older than this is dropped: `busy` after 10 minutes, `end` and `login` never, the rest after a day.
fn stale_ms(state: &str) -> f64 {
    match state {
        "busy" => 600_000.0,
        "end" | "login" => f64::INFINITY,
        _ => 86_400_000.0,
    }
}

/// Whether `pid` is a live process: the one probe, which spawns nothing.
///
/// Signal 0 answers with or without `/proc`, and a process of another user counts. A zombie is dead where it can be
/// told: an unreaped child of this process anywhere, any other where `/proc` shows it. Pid 0 is never a process.
#[must_use]
pub fn pid_alive(pid: u32) -> bool {
    let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };

    matches!(test_kill_process(target), Ok(()) | Err(Errno::PERM))
        && !exited_child(target)
        && !fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| is_zombie(&stat))
}

/// Asked without reaping, so the parent can still collect the status.
fn exited_child(pid: Pid) -> bool {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;

    waitid(WaitId::Pid(pid), options).is_ok_and(|status| status.is_some())
}

/// The state letter follows the parenthesised command name, which may itself hold parentheses.
fn is_zombie(stat: &str) -> bool {
    stat.rsplit_once(')')
        .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
}

#[must_use]
pub fn agent_state_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.json"))
}

#[must_use]
pub fn at_rest(state: Option<&str>) -> bool {
    state.is_none_or(|word| AT_REST.contains(&word))
}

/// Whether no turn is in progress, for work that waits for one to end.
///
/// A record too old to show still counts by its word, so a long idle agent is at rest and a stale `busy` is not; no
/// record means no turn ran.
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

fn mtime_ms(path: &Path) -> Option<f64> {
    let since = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;

    Some(since.as_secs_f64() * 1000.0)
}

/// Markers of `ws` younger than `SUBAGENT_MAX_MS`; a missing dir or unreadable marker counts none.
fn running_subagents(meta: &Path, ws: &str, now: f64) -> usize {
    let Ok(dir) = fs::read_dir(meta.join("agent").join(format!("{ws}.sub"))) else {
        return 0;
    };

    dir.filter_map(Result::ok)
        .filter(|entry| mtime_ms(&entry.path()).is_some_and(|ms| now - ms < SUBAGENT_MAX_MS))
        .count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDetail {
    pub state: String,
    /// Running subagents plus live background shells.
    pub agents: usize,
}

/// The recorded state and agent count; none when absent, unreadable or stale (`busy` lives while a subagent runs).
///
/// `done` reads as `bg` while a subagent or background shell lives. A `bg` pid outside `1..=u32::MAX` or not whole
/// counts as dead.
#[must_use]
pub fn agent_detail(
    meta: &Path,
    ws: &str,
    now: f64,
    alive: &dyn Fn(u32) -> bool,
) -> Option<AgentDetail> {
    recorded(meta, ws, now, alive)
        .filter(|(_, stale)| !stale)
        .map(|(detail, _)| detail)
}

/// Whether a readable record says the agent rests, however old it is.
#[must_use]
pub fn recorded_rest(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> bool {
    recorded(meta, ws, now, alive).is_some_and(|(detail, _)| at_rest(Some(&detail.state)))
}

/// The detail of the record and whether it is stale.
fn recorded(
    meta: &Path,
    ws: &str,
    now: f64,
    alive: &dyn Fn(u32) -> bool,
) -> Option<(AgentDetail, bool)> {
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

    let expired =
        at.is_some_and(|at| now - at > stale_ms(known)) && !(*known == "busy" && subagents > 0);
    let agents = subagents.saturating_add(live_bg);
    let state = if *known == "done" && subagents > 0 {
        "busy"
    } else if *known == "done" && live_bg > 0 {
        "bg"
    } else {
        known
    };

    let detail = AgentDetail {
        state: state.to_owned(),
        agents,
    };

    Some((detail, expired))
}

#[must_use]
pub fn agent_state(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> Option<String> {
    agent_detail(meta, ws, now, alive).map(|detail| detail.state)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{
        agent_detail, agent_state, at_rest, is_zombie, pid_alive, recorded_rest, stale_ms,
    };

    #[rstest]
    #[case::this_process(std::process::id(), true)]
    #[case::another_users(1, true)]
    #[case::never_a_process(0, false)]
    #[case::unused(999_999_999, false)]
    #[case::past_the_pid_range(u32::MAX, false)]
    fn a_pid_is_alive_only_while_a_process_has_it(#[case] pid: u32, #[case] want: bool) {
        assert_eq!(pid_alive(pid), want);
    }

    #[rstest]
    #[case::zombie("7 (sh) Z 1 7", true)]
    #[case::running("7 (sh) R 1 7", false)]
    #[case::parentheses_in_the_name("7 (a) Z (b) S 1 7", false)]
    #[case::unreadable("", false)]
    fn a_zombie_is_read_after_the_command_name(#[case] stat: &str, #[case] want: bool) {
        assert_eq!(is_zombie(stat), want);
    }

    #[test]
    fn an_exited_child_not_yet_reaped_is_dead() -> std::io::Result<()> {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

        let mut child = std::process::Command::new("true").spawn()?;
        let exited = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;

        waitid(WaitId::Pid(Pid::from_child(&child)), exited)?;

        assert!(!pid_alive(child.id()));
        child.wait().map(drop)
    }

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

    #[rstest]
    #[case::old_done(r#"{"state":"done","at":1}"#, false, true)]
    #[case::old_done_with_a_live_shell(r#"{"state":"done","bg":[42],"at":1}"#, true, false)]
    #[case::old_busy(r#"{"state":"busy","at":1}"#, false, false)]
    #[case::unreadable("x", false, false)]
    fn only_a_readable_record_rests(#[case] text: &str, #[case] alive: bool, #[case] want: bool) {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::create_dir_all(dir.path().join("agent")).expect("mkdir");
        std::fs::write(dir.path().join("agent/w.json"), text).expect("write");

        assert_eq!(
            recorded_rest(dir.path(), "w", 1_000_000_000.0, &|_| alive),
            want
        );
    }

    #[test]
    fn stale_ms_table() {
        assert_eq!(
            (stale_ms("busy"), stale_ms("idle"), stale_ms("end")),
            (600_000.0, 86_400_000.0, f64::INFINITY)
        );
    }
}
