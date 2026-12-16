//! The real watch tick: reads and effects behind `WatchPort` for the daemon, and the beat
//! that decides when one runs (`claim_watch`, then the single-flight on `State.watchPid`, as a sidebar's `watchTurn` did).
//!
//! What has no Rust port yet (a per-workspace snapshot of agent, cache, multiplexer and stack state, and every effect that
//! opens a tab, types or removes) goes through the hidden `overbridge watch effect <kind>`, which prints JSON. One
//! snapshot per tick, one process per effect, each with a time limit.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_fs::{LockPolicy, SystemPace, UpdateError, read_json, update_json, write_atomic};
use ob_gh::{
    MAX_PAGE_SIZE, PrListKind, bundle_file, context_dir, parse_utc, read_prlist, read_stored,
};
use ob_proto::agent::AgentState;
use ob_proto::state::{State, WatchEntry, WorkspaceState};
use ob_watch::{
    MainBreak, PrFacts, WATCH_STARTUP_MS, WATCH_TICK_MS, WatchConfig, claim_watch, read_main_red,
    release_watch, take_single_flight,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::files::pid_alive;
use crate::reclaim_run::iso;
use crate::watch_nudge::StackLayer;
use crate::watch_tick::{
    AgentInfo, HeldContext, WATCH_ROWS_MAX_AGE_MS, WatchActs, WatchAgents, WatchPrs, WatchReport,
    WatchRepos, WatchRows, WatchStore, WsCache, watch_tick,
};

/// How long the snapshot, a read or a one-line effect may run.
const READ_MS: u64 = 60_000;
/// A delivery may recreate a workspace (fetch, checkout, scaffold).
const DELIVER_MS: u64 = 300_000;
/// The pre and post ticks run the local review, the check wake, the blockers and the review environments.
const EXTRA_MS: u64 = 300_000;
/// `gh api graphql` for the default branches' checks.
const MAIN_RED_MS: u64 = 30_000;
/// How long a removal mark hides the workspace before its worker has written its pid (`REMOVING_GRACE_MS`).
const REMOVING_GRACE_MS: u64 = 30_000;

/// `<meta>/obd-watch.json`: written by the daemon that runs the watch, read by the sidebars so they stop starting a TS tick.
#[must_use]
pub fn marker_path(meta: &Path) -> PathBuf {
    meta.join("obd-watch.json")
}

/// `<meta>/watch-status.json`: what the last tick left unwatched, for `overbridge watch ls`.
#[must_use]
pub fn status_path(meta: &Path) -> PathBuf {
    meta.join("watch-status.json")
}

/// Publish the marker with a fresh heartbeat.
pub fn write_marker(meta: &Path, pid: u32, at: u64) {
    let text = json!({ "pid": pid, "at": at }).to_string();
    if let Err(err) = write_atomic(&marker_path(meta), text.as_bytes()) {
        tracing::warn!(error = %err, "could not write the watch marker");
    }
}

/// Remove the marker while it is still ours.
pub fn clear_marker(meta: &Path, pid: u32) {
    let ours = std::fs::read_to_string(marker_path(meta))
        .ok()
        .and_then(|time| serde_json::from_str::<Value>(&time).ok())
        .is_some_and(|value| value.get("pid").and_then(Value::as_u64) == Some(u64::from(pid)));
    if ours {
        let _removed = std::fs::remove_file(marker_path(meta));
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |item| {
            u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Run `argv` for at most `ms`, with `input` on stdin; what it printed when it exited 0.
fn exec(rt: &Handle, argv: &[String], input: &str, ms: u64) -> Result<String, String> {
    let (program, rest) = argv.split_first().ok_or("no command")?;
    rt.block_on(async {
        let mut child = tokio::process::Command::new(program)
            .args(rest)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| format!("could not start {program}: {err}"))?;
        let stdin = child.stdin.take();
        let run = async {
            if let Some(mut stdin) = stdin {
                use tokio::io::AsyncWriteExt as _;
                // a child that exits before reading closes the pipe: its exit status says why
                let _written = stdin.write_all(input.as_bytes()).await;
            }
            child.wait_with_output().await
        };
        let out = tokio::time::timeout(Duration::from_millis(ms), run)
            .await
            .ok()
            .ok_or_else(|| format!("{program} took longer than {}s", ms / 1000))?
            .map_err(|err| err.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!("{program} exited with {}", out.status))
        }
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AgentFacts {
    state: Option<String>,
    at_ms: Option<u64>,
    turn_start_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CacheFacts {
    prs_open: Option<bool>,
    merged: Option<bool>,
    title: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WsFacts {
    agent: AgentFacts,
    cache: CacheFacts,
    has_agent_pane: bool,
    waits_on_checks: bool,
    proposals: u64,
}

#[derive(Debug, Default, Deserialize)]
struct LocalLayer {
    branch: String,
    pr: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct StackFacts {
    display: Vec<Vec<String>>,
    local: Vec<Vec<LocalLayer>>,
}

/// The snapshot `overbridge watch effect facts` prints.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Facts {
    watch: Value,
    github_orgs: Vec<String>,
    reviews_on: bool,
    in_session: bool,
    focused: Option<String>,
    workspaces: BTreeMap<String, WsFacts>,
    repos: BTreeMap<String, Option<String>>,
    stacks: BTreeMap<String, StackFacts>,
}

/// What the daemon needs to run the watch.
#[derive(Debug, Clone)]
pub struct WatchRunner {
    /// The meta dir.
    pub meta: PathBuf,
    /// The daemon's pid, the single-flight owner.
    pub pid: u32,
    /// The command that starts `overbridge`.
    pub shim: Vec<String>,
}

struct Port<'a> {
    run: &'a WatchRunner,
    rt: &'a Handle,
    facts: Facts,
    woken: BTreeSet<String>,
}

impl Port<'_> {
    fn effect(&self, kind: &str, input: &Value, ms: u64) -> Result<Value, String> {
        let mut argv = self.run.shim.clone();
        argv.extend(["watch".into(), "effect".into(), kind.into()]);
        let out = exec(self.rt, &argv, &input.to_string(), ms)?;
        let reply: Value = serde_json::from_str(out.trim())
            .map_err(|err| format!("watch effect {kind}: {err}"))?;
        if reply.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(reply.get("value").cloned().unwrap_or(Value::Null))
        } else {
            Err(reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("failed")
                .to_owned())
        }
    }

    fn state_file(&self) -> PathBuf {
        self.run.meta.join("state.json")
    }

    fn ws(&self, ws: &str) -> Option<&WsFacts> {
        self.facts.workspaces.get(ws)
    }
}

#[expect(
    clippy::panic,
    reason = "the literal is a valid state, so this never runs"
)]
fn fallback_state() -> State {
    serde_json::from_value(json!({ "version": 1, "workspaces": {} }))
        .unwrap_or_else(|err| panic!("a literal state parses: {err}"))
}

impl WatchStore for Port<'_> {
    fn config(&self) -> WatchConfig {
        WatchConfig::from_json(&self.facts.watch)
    }
    fn state(&self) -> State {
        read_json(&self.state_file())
            .ok()
            .flatten()
            .unwrap_or_else(fallback_state)
    }
    fn update(&mut self, change: &mut dyn FnMut(&mut State)) {
        let done = update_json(
            &self.state_file(),
            &self.run.meta.join("state.lock"),
            LockPolicy::default(),
            &SystemPace,
            fallback_state,
            |text: &mut State| {
                change(text);
                Ok::<(), std::convert::Infallible>(())
            },
        );
        if let Err(err) = done {
            tracing::warn!(error = ?err, "watch: could not update state.json");
        }
    }
    fn now(&self) -> u64 {
        epoch_ms()
    }
    fn log(&self, line: &str) {
        tracing::info!("watch: {line}");
    }
}

impl WatchPrs for Port<'_> {
    fn rows(&self) -> Option<WatchRows> {
        let list = read_prlist(&self.run.meta, PrListKind::Prs);
        let age = epoch_ms().saturating_sub(list.at);
        if list.error.is_some() || list.at == 0 || age > WATCH_ROWS_MAX_AGE_MS {
            return None;
        }
        // recent merges ride in the same cache for the panel; to the watch a merged PR is one that left the list
        let open: Vec<PrFacts> = list
            .rows
            .into_iter()
            .filter_map(|reply| serde_json::from_value::<PrFacts>(reply).ok())
            .filter(|reply| !reply.merged)
            .collect();
        Some(WatchRows {
            complete: open.len() < MAX_PAGE_SIZE,
            rows: open,
            owners: self
                .facts
                .github_orgs
                .iter()
                .map(|item| item.to_lowercase())
                .collect(),
        })
    }
    fn context(&self, slug: &str, pr: u64) -> Option<HeldContext> {
        let bundle = read_stored(&self.run.meta, slug, pr)?;
        let file = context_dir(&self.run.meta).join(bundle_file(slug, pr));
        Some(HeldContext {
            bundle,
            file: file.to_string_lossy().into_owned(),
        })
    }
    fn main_red(&self, slugs: &[String]) -> BTreeMap<String, MainBreak> {
        read_main_red(slugs, |query| {
            let argv = ["gh", "api", "graphql", "-f", &format!("query={query}")].map(str::to_owned);
            // gh exits 1 when one repo errors yet still prints the others
            exec_any(self.rt, &argv, MAIN_RED_MS)
        })
    }
    fn cache(&self, ws: &str) -> WsCache {
        self.ws(ws).map_or_else(WsCache::default, |entry| WsCache {
            prs_open: entry.cache.prs_open,
            merged: entry.cache.merged == Some(true),
            title: entry.cache.title.clone(),
        })
    }
    fn open_proposals(&self, ws: &str) -> u64 {
        self.ws(ws).map_or(0, |entry| entry.proposals)
    }
}

impl WatchAgents for Port<'_> {
    fn agent(&self, ws: &str) -> AgentInfo {
        let left = self.ws(ws).map(|item| &item.agent);
        AgentInfo {
            state: left
                .and_then(|left| left.state.clone())
                .and_then(|text| serde_json::from_value::<AgentState>(Value::String(text)).ok()),
            at_ms: left.and_then(|left| left.at_ms),
            turn_start_ms: left.and_then(|left| left.turn_start_ms),
        }
    }
    fn clean(&self, ws: &str) -> bool {
        // unreadable git means unsaved work may be there: never claim it clean
        self.effect("clean", &json!({ "ws": ws }), READ_MS)
            .is_ok_and(|value| value.as_bool() == Some(true))
    }
    fn has_agent_pane(&self, ws: &str) -> bool {
        self.ws(ws).is_none_or(|item| item.has_agent_pane)
    }
    fn waits_on_checks(&self, ws: &str) -> bool {
        self.woken.contains(ws) || self.ws(ws).is_some_and(|item| item.waits_on_checks)
    }
    fn focused(&self) -> Option<String> {
        self.facts.focused.clone()
    }
}

impl WatchRepos for Port<'_> {
    fn slug(&self, repo: &str) -> Option<String> {
        self.facts.repos.get(repo).cloned().flatten()
    }
    fn repo_of(&self, slug: &str) -> Option<String> {
        self.facts
            .repos
            .iter()
            .find(|(_, text)| {
                text.as_deref()
                    .is_some_and(|text| text.eq_ignore_ascii_case(slug))
            })
            .map(|(name, _)| name.clone())
    }
    fn layers(&self, repo: &str, branch: &str) -> Vec<String> {
        self.facts
            .stacks
            .get(repo)
            .and_then(|text| {
                text.display
                    .iter()
                    .find(|line| line.iter().any(|right| right == branch))
            })
            .filter(|line| line.len() > 1)
            .cloned()
            .unwrap_or_default()
    }
    fn stack_layers(&self, repo: &str, branch: &str) -> Option<Vec<StackLayer>> {
        self.facts
            .stacks
            .get(repo)?
            .local
            .iter()
            .find(|line| line.iter().any(|item| item.branch == branch))
            .filter(|line| line.len() > 1)
            .map(|line| {
                line.iter()
                    .map(|item| StackLayer {
                        branch: item.branch.clone(),
                        pr: item.pr,
                    })
                    .collect()
            })
    }
    fn holder(&self, repo: &str, branch: &str, pr: u64) -> Result<Option<String>, String> {
        self.effect(
            "holder",
            &json!({ "repo": repo, "branch": branch, "pr": pr }),
            READ_MS,
        )
        .map(|value| value.as_str().map(str::to_owned))
    }
}

impl WatchActs for Port<'_> {
    fn is_removing(&self, item: &WorkspaceState) -> bool {
        let Some(removing) = &item.removing else {
            return false;
        };
        if let Some(pid) = removing.pid {
            return u32::try_from(pid).is_ok_and(pid_alive);
        }
        parse_utc(&removing.since)
            .is_some_and(|since| epoch_ms().saturating_sub(since) < REMOVING_GRACE_MS)
    }
    fn remove(&mut self, ws: &str) -> Option<String> {
        match self.effect("remove", &json!({ "ws": ws }), READ_MS) {
            Ok(Value::String(refusal)) => Some(refusal),
            Ok(_) => None,
            Err(err) => Some(err),
        }
    }
    fn deliver(&mut self, entry: &WatchEntry, prompt: &str) -> Result<String, String> {
        let entry = serde_json::to_value(entry).map_err(|err| err.to_string())?;
        self.effect(
            "deliver",
            &json!({ "entry": entry, "prompt": prompt }),
            DELIVER_MS,
        )
        .map(|value| value.as_str().unwrap_or("sent").to_owned())
    }
    fn nudge(&mut self, ws: &str, prompt: &str) -> Result<(), String> {
        self.effect("nudge", &json!({ "ws": ws, "prompt": prompt }), READ_MS)
            .map(|_| ())
    }
    fn thaw(&mut self, ws: &str) -> Result<(), String> {
        self.effect("thaw", &json!({ "ws": ws }), DELIVER_MS)
            .map(|_| ())
    }
}

/// Like `exec`, but a non-zero exit still gives what was printed.
fn exec_any(rt: &Handle, argv: &[String], ms: u64) -> String {
    let Some((program, rest)) = argv.split_first() else {
        return String::new();
    };
    rt.block_on(async {
        let Ok(child) = tokio::process::Command::new(program)
            .args(rest)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        else {
            return String::new();
        };
        tokio::time::timeout(Duration::from_millis(ms), child.wait_with_output())
            .await
            .ok()
            .and_then(Result::ok)
            .map_or_else(String::new, |item| {
                String::from_utf8_lossy(&item.stdout).into_owned()
            })
    })
}

/// `watch-status.json`, as `writeStatus` wrote it.
fn write_status(meta: &Path, state: &State, report: &WatchReport, now: u64) {
    #[expect(
        clippy::cast_precision_loss,
        reason = "epoch milliseconds are far below 2^53"
    )]
    let mut status = json!({
        "at": iso(now as f64),
        "watched": state.watching.as_ref().map_or(0, BTreeMap::len),
        "notWatched": report.not_watched.iter().map(|(key, reason)| json!({ "key": key, "reason": reason })).collect::<Vec<_>>(),
    });
    if let Some(fields) = status.as_object_mut() {
        if let Some(error) = &report.error {
            fields.insert("error".into(), json!(error));
        }
        if !report.nudge.duplicates.is_empty() {
            let dupes: Vec<Value> = report
                .nudge
                .duplicates
                .iter()
                .map(|(ws, of)| json!({ "ws": ws, "of": of }))
                .collect();
            fields.insert("duplicates".into(), Value::Array(dupes));
        }
    }
    let text = serde_json::to_string_pretty(&status).unwrap_or_default();
    if let Err(err) = write_atomic(&status_path(meta), format!("{text}\n").as_bytes()) {
        tracing::warn!(error = %err, "watch: could not write the status");
    }
}

/// Whether a tick is due, and if so, take it: the state edit is one under the lock, so a sidebar's TS tick and this one never both claim it.
fn claim(run: &WatchRunner, now: u64, interval: u64) -> bool {
    let done = update_json(
        &run.meta.join("state.json"),
        &run.meta.join("state.lock"),
        LockPolicy::default(),
        &SystemPace,
        fallback_state,
        |text: &mut State| Ok::<bool, std::convert::Infallible>(claim_watch(text, now, interval)),
    );
    match done {
        Ok(taken) => taken,
        Err(UpdateError::Fs(err)) => {
            tracing::warn!(error = %err, "watch: could not claim the tick");
            false
        }
        Err(UpdateError::Aborted(never)) => match never {},
    }
}

/// Take the watch tick for this daemon unless a live process holds it.
fn take_flight(run: &WatchRunner) -> bool {
    let pid = u64::from(run.pid);
    update_json(
        &run.meta.join("state.json"),
        &run.meta.join("state.lock"),
        LockPolicy::default(),
        &SystemPace,
        fallback_state,
        |text: &mut State| {
            Ok::<bool, std::convert::Infallible>(take_single_flight(text, pid, |holder| {
                u32::try_from(holder).is_ok_and(pid_alive)
            }))
        },
    )
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "watch: could not take the tick");
        false
    })
}

/// Holds the tick for its scope: a panic still lets go of `State.watchPid`.
struct Flight<'a>(&'a WatchRunner);

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        release_flight(self.0);
    }
}

fn release_flight(run: &WatchRunner) {
    let pid = u64::from(run.pid);
    let _released = update_json(
        &run.meta.join("state.json"),
        &run.meta.join("state.lock"),
        LockPolicy::default(),
        &SystemPace,
        fallback_state,
        |text: &mut State| {
            release_watch(text, pid);
            Ok::<(), std::convert::Infallible>(())
        },
    );
}

/// One beat of the watch (`runWatchTick`): when the interval has come, take the tick, run the extras the TS side still owns,
/// the PR tick, then the blockers and the review environments. `Skipped` when it was not due or another process holds it.
pub fn beat(run: &WatchRunner, rt: &Handle, first: bool) -> Beat {
    let interval = if first {
        WATCH_STARTUP_MS
    } else {
        WATCH_TICK_MS
    };
    if !claim(run, epoch_ms(), interval) || !take_flight(run) {
        return Beat::Skipped;
    }
    let _flight = Flight(run);
    tick(run, rt)
}

/// How a beat ended.
#[derive(Debug)]
pub enum Beat {
    /// Not due, held by another process, or nothing to watch.
    Skipped,
    /// The tick ran.
    Ran(Box<WatchReport>),
    /// The tick could not start: no snapshot, or no multiplexer session to act in.
    Failed,
}

fn tick(run: &WatchRunner, rt: &Handle) -> Beat {
    let mut port = Port {
        run,
        rt,
        facts: Facts::default(),
        woken: BTreeSet::new(),
    };
    let extra = |port: &Port<'_>, kind: &str| port.effect(kind, &json!({}), EXTRA_MS);
    match extra(&port, "pre") {
        Ok(value) => {
            port.woken = value
                .get("woken")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect();
        }
        Err(err) => tracing::warn!(error = err, "watch: the pre-tick extras failed"),
    }
    match port
        .effect("facts", &json!({}), READ_MS)
        .and_then(|value| serde_json::from_value::<Facts>(value).map_err(|err| err.to_string()))
    {
        Ok(facts) => port.facts = facts,
        Err(err) => {
            tracing::warn!(
                error = err,
                "watch: could not read the snapshot; no tick this beat"
            );
            return Beat::Failed;
        }
    }
    if !port.facts.in_session {
        tracing::warn!(
            "watch: no multiplexer session, so nothing can be typed or removed; no tick this beat"
        );
        return Beat::Failed;
    }
    let enabled = port.config().enabled;
    if !enabled && !port.facts.reviews_on {
        return Beat::Skipped;
    }
    let report = enabled.then(|| {
        let report = watch_tick(&mut port);
        write_status(&run.meta, &port.state(), &report, epoch_ms());
        report
    });
    if let Err(err) = extra(&port, "post") {
        tracing::warn!(error = err, "watch: the post-tick extras failed");
    }
    report.map_or(Beat::Skipped, |reply| Beat::Ran(Box::new(reply)))
}

/// A beat running longer than this is wedged: the marker stops, so the sidebars' tick takes over.
const WEDGED_MS: u64 = 600_000;
/// Failed beats in a row after which the daemon hands the watch back.
const MAX_FAILED_BEATS: u32 = 3;

/// Clears the busy flag when the beat ends, even by a panic.
struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The daemon's watch timer: polls often, ticks when due, and never two at once.
#[derive(Debug)]
pub struct WatchTimer {
    run: WatchRunner,
    busy: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    failed: Arc<AtomicU32>,
    began: Arc<AtomicU64>,
}

impl WatchTimer {
    /// A timer for `run`.
    #[must_use]
    pub fn new(run: WatchRunner) -> Self {
        Self {
            run,
            busy: Arc::new(AtomicBool::new(false)),
            started: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicU32::new(0)),
            began: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Keep the marker fresh while the watch works, and start a beat on a blocking thread unless the last one is still running.
    /// Failing or wedged beats stop the marker, so a sidebar's tick takes the watch back.
    pub fn poll(&self) {
        let now = epoch_ms();
        let began = self.began.load(Ordering::Acquire);
        let wedged = began != 0 && now.saturating_sub(began) > WEDGED_MS;
        if self.failed.load(Ordering::Acquire) < MAX_FAILED_BEATS && !wedged {
            write_marker(&self.run.meta, self.run.pid, now);
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let run = self.run.clone();
        let busy = Busy(Arc::clone(&self.busy));
        let (started, failed, began) = (
            Arc::clone(&self.started),
            Arc::clone(&self.failed),
            Arc::clone(&self.began),
        );
        let rt = Handle::current();
        tokio::task::spawn_blocking(move || {
            let _busy = busy;
            began.store(now, Ordering::Release);
            let first = !started.swap(true, Ordering::AcqRel);
            match beat(&run, &rt, first) {
                Beat::Ran(report) => {
                    failed.store(0, Ordering::Release);
                    tracing::info!(
                        enrolled = report.enrolled.len(),
                        fired = report.fired.len(),
                        removed = report.removed.len(),
                        dropped = report.dropped.len(),
                        nudged = report.nudge.nudged.len(),
                        "watch tick"
                    );
                }
                Beat::Failed => {
                    if failed.fetch_add(1, Ordering::AcqRel) + 1 == MAX_FAILED_BEATS {
                        tracing::warn!(
                            "watch: {MAX_FAILED_BEATS} failed beats in a row; handing the watch back to the sidebars"
                        );
                    }
                }
                Beat::Skipped => {}
            }
            began.store(0, Ordering::Release);
        });
    }

    /// Hand the watch back to the sidebars.
    pub fn retire(&self) {
        clear_marker(&self.run.meta, self.run.pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    /// A shim that records each call's kind in `<dir>/calls` and prints nothing.
    fn recording_shim(dir: &Path) -> Vec<String> {
        [
            "sh",
            "-c",
            "echo \"$3\" >> \"$0\"",
            &dir.join("calls").to_string_lossy(),
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn setup(state: &Value) -> (tempfile::TempDir, WatchRunner) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), state.to_string()).unwrap();
        let run = WatchRunner {
            meta: dir.path().to_path_buf(),
            pid: std::process::id() + 1,
            shim: recording_shim(dir.path()),
        };
        (dir, run)
    }

    fn state_of(dir: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap()
    }

    fn calls(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("calls")).map_or_else(
            |_| Vec::new(),
            |time| time.lines().map(str::to_owned).collect(),
        )
    }

    #[test]
    fn a_live_other_holder_keeps_the_tick_and_nothing_runs() {
        let live = std::process::id();
        let (dir, run) = setup(&json!({ "version": 1, "workspaces": {}, "watchPid": live }));

        assert!(matches!(beat(&run, rt().handle(), true), Beat::Skipped));

        assert_eq!(calls(dir.path()), Vec::<String>::new());
        assert_eq!(state_of(dir.path())["watchPid"], json!(live));
    }

    #[test]
    fn a_dead_holder_is_taken_over_the_tick_runs_and_the_hold_is_released() {
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        let (dir, run) = setup(
            &json!({ "version": 1, "workspaces": {}, "watchPid": dead, "futureField": { "a": [1, 2] } }),
        );

        beat(&run, rt().handle(), true);

        assert_eq!(
            calls(dir.path()),
            vec!["pre".to_owned(), "facts".to_owned()]
        );
        let after = state_of(dir.path());
        assert_eq!(after.get("watchPid"), None);
        assert_eq!(after["futureField"], json!({ "a": [1, 2] }));
    }

    #[test]
    fn a_tick_claimed_this_interval_is_not_taken_again() {
        let (dir, run) = setup(&json!({ "version": 1, "workspaces": {} }));
        let handle = rt();

        beat(&run, handle.handle(), true);
        let first = calls(dir.path()).len();
        beat(&run, handle.handle(), false);

        assert_eq!((first, calls(dir.path()).len()), (2, 2));
        assert!(state_of(dir.path())["watchAt"].as_u64().is_some());
    }

    #[test]
    fn the_facts_document_the_typescript_side_prints_reads_into_the_port() {
        let doc = json!({
            "watch": { "enabled": true, "bots": [] },
            "inSession": true,
            "focused": "ws1",
            "workspaces": { "ws1": {
                "agent": { "state": "done", "atMs": 5, "turnStartMs": 3 },
                "cache": { "prsOpen": true, "merged": false, "title": "t" },
                "hasAgentPane": true, "waitsOnChecks": true, "proposals": 2, "removing": false
            } },
            "repos": { "app": "acme/app" },
            "stacks": {},
        });
        let facts: Facts = serde_json::from_value(doc).unwrap();
        let ws = &facts.workspaces["ws1"];

        assert_eq!(
            (
                facts.in_session,
                facts.focused.as_deref(),
                ws.agent.at_ms,
                ws.agent.turn_start_ms,
                ws.has_agent_pane,
                ws.waits_on_checks,
                ws.proposals,
                ws.cache.prs_open,
                facts.repos["app"].as_deref()
            ),
            (
                true,
                Some("ws1"),
                Some(5),
                Some(3),
                true,
                true,
                2,
                Some(true),
                Some("acme/app")
            )
        );
    }

    #[test]
    fn a_dropped_busy_flag_is_clear_even_after_a_panic() {
        let flag = Arc::new(AtomicBool::new(true));
        let held = Arc::clone(&flag);
        let result = std::panic::catch_unwind(move || {
            let _busy = Busy(held);
            panic!("the beat failed");
        });

        assert!(result.is_err());
        assert!(!flag.load(Ordering::Acquire));
    }

    #[test]
    fn the_marker_names_this_daemon_until_it_retires() {
        let dir = tempfile::tempdir().unwrap();

        write_marker(dir.path(), 77, 1234);
        assert_eq!(
            std::fs::read_to_string(marker_path(dir.path())).unwrap(),
            r#"{"pid":77,"at":1234}"#
        );

        clear_marker(dir.path(), 78);
        assert!(marker_path(dir.path()).exists());
        clear_marker(dir.path(), 77);
        assert!(!marker_path(dir.path()).exists());
    }
}
