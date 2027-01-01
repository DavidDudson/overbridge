//! Whether a workspace's agent still owes the end of a turn, and who the agent is.
//!
//! Hooks write the evidence as they go (the turn receipt, the card's state, one marker per open call), so it
//! outlives a session that is killed. `<meta>/agent/<ws>.settled` says nothing is owed: a deliberate stop, or
//! the resume already asked for.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::write_atomic;

/// A call that had not ended. Only the tool and the card's label: never its input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCall {
    pub tool: String,
    pub action: Option<String>,
}

/// What a turn that never ended was doing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Owed {
    pub calls: Vec<OpenCall>,
}

fn agent(meta: &Path, ws: &str, suffix: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.{suffix}"))
}

fn json_at(file: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn put(file: &Path, body: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }

    write_atomic(file, body.as_bytes()).map_err(std::io::Error::other)
}

/// The open calls of the main agent.
fn open_calls(meta: &Path, ws: &str) -> Vec<OpenCall> {
    let dir = agent(meta, ws, "calls");
    if dir.join(".stopped").exists() {
        return Vec::new();
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();

    files
        .iter()
        .filter_map(|file| json_at(file))
        .filter(|call| text(call, "agent") == Some(""))
        .filter_map(|call| {
            Some(OpenCall {
                tool: text(&call, "tool")?.to_owned(),
                action: text(&call, "action").map(str::to_owned),
            })
        })
        .collect()
}

/// What the live evidence says is owed.
fn live(meta: &Path, ws: &str) -> Option<Owed> {
    let calls = open_calls(meta, ws);
    let unended = json_at(&agent(meta, ws, "turn.json"))
        .is_some_and(|turn| turn.get("startedAt").is_some() && turn.get("endedAt").is_none());
    let working = json_at(&agent(meta, ws, "json"))
        .is_some_and(|card| matches!(text(&card, "state"), Some("busy" | "waiting")));

    (unended || working || !calls.is_empty()).then_some(Owed { calls })
}

/// What [`keep`] stored.
fn kept(meta: &Path, ws: &str) -> Option<Owed> {
    let record = json_at(&agent(meta, ws, "interrupted.json"))?;
    let calls = record
        .get("calls")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|call| {
            Some(OpenCall {
                tool: text(call, "tool")?.to_owned(),
                action: text(call, "action").map(str::to_owned),
            })
        })
        .collect();

    Some(Owed { calls })
}

/// Store what is owed before a session boundary erases the evidence.
///
/// # Errors
///
/// The record cannot be written.
pub fn keep(meta: &Path, ws: &str) -> std::io::Result<()> {
    if agent(meta, ws, "settled").exists() || kept(meta, ws).is_some() {
        return Ok(());
    }
    let Some(owed) = live(meta, ws) else {
        return Ok(());
    };
    let calls: Vec<Value> = owed
        .calls
        .iter()
        .map(|call| json!({"tool": call.tool, "action": call.action}))
        .collect();

    put(
        &agent(meta, ws, "interrupted.json"),
        &json!({ "calls": calls }).to_string(),
    )
}

/// Nothing is owed: a person or overbridge stopped the agent, or its resume was asked for.
///
/// # Errors
///
/// The marker cannot be written.
pub fn settle(meta: &Path, ws: &str) -> std::io::Result<()> {
    put(&agent(meta, ws, "settled"), "")?;
    drop(fs::remove_file(agent(meta, ws, "interrupted.json")));

    Ok(())
}

/// A new prompt starts a turn: what was settled or kept before it no longer applies.
pub fn prompted(meta: &Path, ws: &str) {
    drop(fs::remove_file(agent(meta, ws, "settled")));
    drop(fs::remove_file(agent(meta, ws, "interrupted.json")));
}

/// This boot's id, so a pid from before a reboot is not taken for a live one; empty where none is published.
#[must_use]
pub fn boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id").map_or_default(|id| id.trim().to_owned())
}

/// Record `pid` as the agent of `ws`, under boot `boot`.
///
/// # Errors
///
/// The record cannot be written.
pub fn set_owner(meta: &Path, ws: &str, pid: u32, boot: &str) -> std::io::Result<()> {
    put(&agent(meta, ws, "owner"), &format!("{pid}\n{boot}"))
}

/// What the agent of `ws` left unfinished, if no agent will finish it.
///
/// It is one kept at a session boundary, else what the evidence shows once the recorded agent is gone. A pid of another boot is gone. A workspace with
/// no recorded agent is left alone.
#[must_use]
pub fn abandoned(meta: &Path, ws: &str, boot: &str, alive: &dyn Fn(u32) -> bool) -> Option<Owed> {
    if agent(meta, ws, "settled").exists() {
        return None;
    }
    if let Some(owed) = kept(meta, ws) {
        return Some(owed);
    }
    let owner = fs::read_to_string(agent(meta, ws, "owner")).ok()?;
    let (pid, since) = owner.split_once('\n')?;
    let running = since == boot && pid.parse().is_ok_and(alive);

    if running { None } else { live(meta, ws) }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    fn world(files: &[(&str, &str)]) -> tempfile::TempDir {
        let meta = tempfile::tempdir().unwrap();
        for (name, body) in files {
            put(&meta.path().join("agent").join(name), body).unwrap();
        }
        set_owner(meta.path(), "w", 7, "b1").unwrap();

        meta
    }

    const ASKING: (&str, &str) = (
        "w.calls/t1",
        r#"{"agent":"","tool":"AskUserQuestion","action":null,"since":1}"#,
    );

    #[rstest]
    #[case::open_question(&[ASKING], true)]
    #[case::turn_with_no_end(&[("w.turn.json", r#"{"startedAt":1}"#)], true)]
    #[case::working_card(&[("w.json", r#"{"state":"busy"}"#)], true)]
    #[case::finished_turn(&[("w.turn.json", r#"{"startedAt":1,"endedAt":2}"#)], false)]
    #[case::calls_after_a_stop(&[ASKING, ("w.calls/.stopped", "")], false)]
    #[case::stopped_on_purpose(&[ASKING, ("w.settled", "")], false)]
    fn a_dead_agent_owes_what_it_left_unfinished(
        #[case] files: &[(&str, &str)],
        #[case] owed: bool,
    ) {
        let meta = world(files);

        assert_eq!(
            abandoned(meta.path(), "w", "b1", &|_| false).is_some(),
            owed
        );
    }

    #[rstest]
    #[case::same_boot("b1", false)]
    #[case::after_a_reboot("b2", true)]
    fn a_live_pid_counts_only_in_its_own_boot(#[case] boot: &str, #[case] owed: bool) {
        let meta = world(&[ASKING]);

        assert_eq!(abandoned(meta.path(), "w", boot, &|_| true).is_some(), owed);
    }

    #[test]
    fn what_was_kept_outlives_the_evidence_until_a_prompt() {
        let meta = world(&[ASKING]);
        keep(meta.path(), "w").unwrap();
        fs::remove_dir_all(meta.path().join("agent/w.calls")).unwrap();

        let owed = abandoned(meta.path(), "w", "b1", &|_| true).unwrap();
        prompted(meta.path(), "w");

        assert_eq!(owed.calls[0].tool, "AskUserQuestion");
        assert_eq!(abandoned(meta.path(), "w", "b1", &|_| true), None);
    }
}
