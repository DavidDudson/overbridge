//! The protocol between `overbridge relaunch` and the agent supervisor.
//!
//! It covers the launcher and request files under
//! `<meta>/agent`, the signal, and the process-tree lookups. Ports `src/agent-supervisor.ts`; the files are the same
//! bytes, so a TypeScript `relaunch` can ask a Rust supervisor and the other way round.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Whether a relaunch resumes the agent's last conversation or starts a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionMode {
    Continue,
    Fresh,
}

/// The running supervisor of a workspace and its agent's pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launcher {
    pub pid: u32,
    pub child: u32,
}

/// What the supervisor does once its agent exits after `overbridge relaunch` asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaunchRequest {
    pub session: SessionMode,
    /// The new agent's first message; empty sends none.
    pub prompt: String,
    pub requested_at_ms: u64,
    /// The host's supervisor waits for the agent to come to rest before it restarts it; such a request does not expire.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub when_idle: bool,
}

/// A request older than this is left over from a relaunch that never happened, and is ignored.
pub const REQUEST_MAX_AGE: Duration = Duration::from_secs(60);

/// The signal `relaunch` sends the supervisor.
pub const RELAUNCH_SIGNAL: &str = "SIGUSR2";

#[must_use]
pub fn launcher_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.launcher.json"))
}

#[must_use]
pub fn relaunch_request_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.relaunch.json"))
}

#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

fn write_atomic<T: Serialize>(file: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = serde_json::to_string(value).map_err(io::Error::other)?;
    text.push('\n');
    ob_fs::write_atomic(file, text.as_bytes()).map_err(Into::into)
}

fn read_value(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// Record the supervisor `launcher` for workspace `ws`.
///
/// # Errors
///
/// The I/O error when the file cannot be written.
pub fn write_launcher(meta: &Path, ws: &str, launcher: Launcher) -> io::Result<()> {
    write_atomic(&launcher_path(meta, ws), &launcher)
}

/// Both fields must be numbers, as the TypeScript reader requires.
#[must_use]
pub fn read_launcher(meta: &Path, ws: &str) -> Option<Launcher> {
    let raw = read_value(&launcher_path(meta, ws))?;
    let pid = u32::try_from(raw.get("pid")?.as_u64()?).ok()?;
    let child = u32::try_from(raw.get("child")?.as_u64()?).ok()?;

    Some(Launcher { pid, child })
}

/// Remove the launcher file when it still names `pid`, so a newer supervisor's file is never removed.
pub fn clear_launcher(meta: &Path, ws: &str, pid: u32) {
    if read_launcher(meta, ws).is_some_and(|launcher| launcher.pid == pid) {
        drop(fs::remove_file(launcher_path(meta, ws)));
    }
}

/// Record a relaunch `request` for workspace `ws`.
///
/// # Errors
///
/// The I/O error when the file cannot be written.
pub fn write_relaunch_request(meta: &Path, ws: &str, request: &RelaunchRequest) -> io::Result<()> {
    write_atomic(&relaunch_request_path(meta, ws), request)
}

/// Parse a stored request; none when it is malformed or older than `REQUEST_MAX_AGE` at `now_ms`.
#[must_use]
pub fn parse_relaunch_request(raw: &Value, now_ms: u64) -> Option<RelaunchRequest> {
    let request: RelaunchRequest = serde_json::from_value(raw.clone()).ok()?;
    let age = now_ms.saturating_sub(request.requested_at_ms);

    (request.when_idle || u128::from(age) <= REQUEST_MAX_AGE.as_millis()).then_some(request)
}

/// Whether a restart of `ws`'s agent waits for it to come to rest.
#[must_use]
pub fn waits_for_rest(meta: &Path, ws: &str) -> bool {
    read_value(&relaunch_request_path(meta, ws))
        .and_then(|raw| serde_json::from_value::<RelaunchRequest>(raw).ok())
        .is_some_and(|request| request.when_idle)
}

/// Read and delete the request, so it applies to one restart only.
#[must_use]
pub fn take_relaunch_request(meta: &Path, ws: &str, now_ms: u64) -> Option<RelaunchRequest> {
    let file = relaunch_request_path(meta, ws);
    let raw = read_value(&file);
    drop(fs::remove_file(&file));

    parse_relaunch_request(&raw?, now_ms)
}

/// The agent's extra argv for a relaunch: `--continue` when resuming, then `--` and the prompt.
#[must_use]
pub fn relaunch_extra(request: &RelaunchRequest) -> Vec<String> {
    let resume = (request.session == SessionMode::Continue).then(|| "--continue".to_owned());

    let prompt = (!request.prompt.is_empty()).then(|| ["--".to_owned(), request.prompt.clone()]);

    resume
        .into_iter()
        .chain(prompt.into_iter().flatten())
        .collect()
}

/// Whether the user closed the session on purpose: the agent record says `end` for `prompt_input_exit`.
#[must_use]
pub fn ended_for_good(meta: &Path, ws: &str) -> bool {
    let file = meta.join("agent").join(format!("{ws}.json"));
    let Some(record) = read_value(&file) else {
        return false;
    };

    record.get("state").and_then(Value::as_str) == Some("end")
        && record.get("reason").and_then(Value::as_str) == Some("prompt_input_exit")
}

/// A process and its parent: all the tree lookups need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcRow {
    pub pid: u32,
    pub ppid: u32,
}

/// `pid` and its ancestors, nearest first, stopping at pid 1, a loop, or after 64 steps.
#[must_use]
pub fn ancestry(pid: u32, parent_of: impl Fn(u32) -> Option<u32>) -> Vec<u32> {
    let mut seen = Vec::new();
    let mut next = Some(pid);
    while let Some(proc) = next {
        if proc <= 1 || seen.contains(&proc) || seen.len() >= 64 {
            break;
        }
        seen.push(proc);
        next = parent_of(proc);
    }

    seen
}

/// The workspace whose supervisor is in `chain`: the one a process with that ancestry runs under.
#[must_use]
pub fn workspace_above<'a>(chain: &[u32], launchers: &'a [(String, Launcher)]) -> Option<&'a str> {
    launchers
        .iter()
        .find(|(_, launcher)| chain.contains(&launcher.pid))
        .map(|(ws, _)| ws.as_str())
}

/// Every descendant of `pid` in `procs`, nearest generation first.
#[must_use]
pub fn descendants(pid: u32, procs: &[ProcRow]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut layer = vec![pid];
    while !layer.is_empty() {
        let next: Vec<u32> = procs
            .iter()
            .filter(|proc| {
                layer.contains(&proc.ppid) && proc.pid != pid && !out.contains(&proc.pid)
            })
            .map(|proc| proc.pid)
            .collect();
        out.extend(&next);
        layer = next;
    }

    out
}

/// Stop `ws`'s agent when its tab is not enough: the supervisor first (so it does not restart the agent), then the
/// agent. Returns the pids signalled.
pub fn stop_launcher_procs(
    meta: &Path,
    ws: &str,
    alive: impl Fn(u32) -> bool,
    mut kill: impl FnMut(u32),
) -> Vec<u32> {
    let Some(launcher) = read_launcher(meta, ws) else {
        return Vec::new();
    };
    let pids: Vec<u32> = [launcher.pid, launcher.child]
        .into_iter()
        .filter(|alive_pid| alive(*alive_pid))
        .collect();
    for pid in &pids {
        kill(*pid);
    }

    pids
}
