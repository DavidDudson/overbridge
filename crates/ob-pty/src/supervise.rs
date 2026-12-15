//! The protocol between `overbridge relaunch` and the agent supervisor: the launcher and request files under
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
    /// The new agent's first message.
    pub prompt: String,
    pub requested_at_ms: u64,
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
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn write_atomic<T: Serialize>(file: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let mut text = serde_json::to_string(value).map_err(io::Error::other)?;
    text.push('\n');
    fs::write(&tmp, text)?;

    fs::rename(&tmp, file)
}

fn read_value(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

pub fn write_launcher(meta: &Path, ws: &str, l: Launcher) -> io::Result<()> {
    write_atomic(&launcher_path(meta, ws), &l)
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
    if read_launcher(meta, ws).is_some_and(|l| l.pid == pid) {
        drop(fs::remove_file(launcher_path(meta, ws)));
    }
}

pub fn write_relaunch_request(meta: &Path, ws: &str, r: &RelaunchRequest) -> io::Result<()> {
    write_atomic(&relaunch_request_path(meta, ws), r)
}

/// Parse a stored request; none when it is malformed or older than `REQUEST_MAX_AGE` at `now_ms`.
#[must_use]
pub fn parse_relaunch_request(raw: &Value, now_ms: u64) -> Option<RelaunchRequest> {
    let request: RelaunchRequest = serde_json::from_value(raw.clone()).ok()?;
    let age = now_ms.saturating_sub(request.requested_at_ms);

    (u128::from(age) <= REQUEST_MAX_AGE.as_millis()).then_some(request)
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
pub fn relaunch_extra(r: &RelaunchRequest) -> Vec<String> {
    let resume = (r.session == SessionMode::Continue).then(|| "--continue".to_owned());

    resume
        .into_iter()
        .chain(["--".to_owned(), r.prompt.clone()])
        .collect()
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
    while let Some(p) = next {
        if p <= 1 || seen.contains(&p) || seen.len() >= 64 {
            break;
        }
        seen.push(p);
        next = parent_of(p);
    }

    seen
}

/// The workspace whose supervisor is in `chain`: the one a process with that ancestry runs under.
#[must_use]
pub fn workspace_above<'a>(chain: &[u32], launchers: &'a [(String, Launcher)]) -> Option<&'a str> {
    launchers
        .iter()
        .find(|(_, l)| chain.contains(&l.pid))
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
            .filter(|p| layer.contains(&p.ppid) && p.pid != pid && !out.contains(&p.pid))
            .map(|p| p.pid)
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
    let Some(l) = read_launcher(meta, ws) else {
        return Vec::new();
    };
    let pids: Vec<u32> = [l.pid, l.child].into_iter().filter(|p| alive(*p)).collect();
    for pid in &pids {
        kill(*pid);
    }

    pids
}
