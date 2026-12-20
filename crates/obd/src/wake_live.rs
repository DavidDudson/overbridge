//! The real ports of the check wake: the queue, agent and multiplexer it reads, the report file it writes, and the effects it
//! reaches the TypeScript for (a tab to reopen, a thaw with a prompt, an icebox).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use num_traits::ToPrimitive as _;
use ob_checkq::hold::{Who, holder_for};
use ob_checkq::ticket::{Hold, Ticket, read_tickets, split_queue};
use ob_checkq::wake::{Batch, Check};
use ob_proto::agent::AgentState;
use ob_proto::state::{State, Workspace};
use ob_watch::is_resting;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::files::pid_alive;
use crate::mux_run::session_mux;
use crate::wake_run::{
    AgentView, Refusal, Tick, WakeActs, WakeConfig, WakeReport, WakeWorld, wake_tick,
};
use crate::watch_facts::agent_facts;
use crate::watch_host::{MuxFacts, deliver_to_live_pane, live_mux_facts};

/// The marker the watch types in front of a task (`WATCH_MARKER`).
const MARKER: &str = "overbridge watch:";

/// `<meta>/../.overbridge/tmp/<ws>/check-wake`: the agent's scratch folder, where it may read.
fn report_dir(root: &Path, ws: &str) -> PathBuf {
    root.join(".overbridge")
        .join("tmp")
        .join(ws)
        .join("check-wake")
}

/// `writeWakeReport`: the results of `batches` in a 0600 file under a 0700 folder; its path.
pub(crate) fn write_report(root: &Path, ws: &str, batches: &[Batch]) -> Result<String, Refusal> {
    let dir = report_dir(root, ws);

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|err| err.to_string())?;
    let kind = fs::symlink_metadata(&dir).map_err(|err| err.to_string())?;

    if kind.file_type().is_symlink() || !kind.is_dir() {
        return Err(format!(
            "{} is not a plain folder, so the check results are not written there; remove it and the next tick writes them",
            dir.display()
        )
        .into());
    }
    let ids = batches
        .iter()
        .map(|batch| batch.id.as_str())
        .collect::<Vec<_>>()
        .join("_");
    let digest = Sha256::digest(ids.as_bytes());
    let name: String = digest
        .iter()
        .take(12)
        .flat_map(|byte| [byte >> 4, byte & 15])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect();
    let file = dir.join(format!("{name}.txt"));

    drop(fs::remove_file(&file));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .map_err(|err| err.to_string())?;

    writeln!(out, "{}", ob_checkq::wake_tick::report(batches)).map_err(|err| err.to_string())?;

    Ok(file.display().to_string())
}

struct Live {
    meta: PathBuf,
    mux: MuxFacts,
    now_ms: f64,
    tickets: Vec<Ticket>,
}

impl WakeWorld for Live {
    fn live(&self, ws: &str, check: &Check) -> bool {
        let hold = Hold {
            stamp: check.stamp.clone(),
            pass_dir: check.pass_dir.clone(),
        };

        holder_for(
            &self.tickets,
            Who {
                ws,
                repo: &check.repo,
                command: &check.command,
            },
            &hold,
        )
        .is_some()
    }

    fn agent(&self, ws: &str) -> AgentView {
        let facts = agent_facts(&self.meta, ws, self.now_ms, &|pid| pid_alive(pid));
        let state: Option<AgentState> = facts
            .state
            .and_then(|word| serde_json::from_value(Value::String(word)).ok());

        AgentView {
            known: state.is_some(),
            resting: is_resting(state.as_ref()),
            at_ms: facts.at_ms.and_then(|at| at.to_i64()),
        }
    }

    fn pane_open(&self, ws: &str) -> bool {
        self.mux.has_agent_pane(ws)
    }

    fn focused(&self) -> Option<String> {
        self.mux.focused.clone()
    }

    fn in_session(&self) -> bool {
        self.mux.in_session
    }
}

type Effect<'a> = &'a mut dyn FnMut(&str, &Value) -> Result<Value, Refusal>;

struct Reach<'a> {
    root: PathBuf,
    meta: PathBuf,
    state: Value,
    effect: Effect<'a>,
}

impl WakeActs for Reach<'_> {
    fn report(&mut self, ws: &str, batches: &[Batch]) -> Result<String, Refusal> {
        write_report(&self.root, ws, batches)
    }

    fn deliver(&mut self, ws: &str, prompt: &str) -> Result<String, Refusal> {
        // a live agent pane just takes the text; opening a tab or pane is the TypeScript effect's work
        if let Some(mux) = session_mux(&self.meta)
            && let Some(sent) = deliver_to_live_pane(&mux, &self.state, ws, prompt)
        {
            return sent.map_err(|err| err.to_string().into());
        }

        (self.effect)("wake-deliver", &json!({ "ws": ws, "prompt": prompt }))
            .map(|value| value.as_str().unwrap_or("sent").to_owned())
    }

    fn thaw(&mut self, ws: &str, prompt: &str) -> Result<(), Refusal> {
        (self.effect)("wake-thaw", &json!({ "ws": ws, "prompt": prompt })).map(|_| ())
    }

    fn icebox(&mut self, ws: &str, next: &str) -> Result<(), Refusal> {
        (self.effect)("wake-icebox", &json!({ "ws": ws, "next": next })).map(|_| ())
    }
}

fn config_of(root: &Path) -> WakeConfig {
    let block = ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE))
        .ok()
        .and_then(|layers| layers.to_json().get("checkWake").cloned());
    let field = |key: &str| block.as_ref().and_then(|body| body.get(key));

    WakeConfig {
        enabled: field("enabled").and_then(Value::as_bool).unwrap_or(true),
        icebox_after_minutes: field("iceboxAfterMinutes")
            .and_then(Value::as_i64)
            .unwrap_or(10),
    }
}

/// The epoch time in ms, whole and as the float the agent files are read against.
fn epoch() -> (i64, f64) {
    let span = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();

    (
        i64::try_from(span.as_millis()).unwrap_or(i64::MAX),
        span.as_secs_f64() * 1000.0,
    )
}

/// One wake tick over the real machine; `effect` runs the TypeScript effects.
pub(crate) fn run(
    meta: &Path,
    state: &State,
    removing: &dyn Fn(&Workspace) -> bool,
    effect: Effect<'_>,
) -> WakeReport {
    let root = meta.parent().unwrap_or(meta).to_path_buf();
    let (now_ms, now) = epoch();
    let (tickets, _dead) = split_queue(
        read_tickets(&meta.join("check-queue"), &BTreeMap::new()),
        |pid| u32::try_from(pid).is_ok_and(pid_alive),
    );
    let world = Live {
        meta: meta.to_path_buf(),
        mux: live_mux_facts(meta),
        now_ms: now,
        tickets,
    };
    let mut acts = Reach {
        root: root.clone(),
        meta: meta.to_path_buf(),
        state: serde_json::to_value(state).unwrap_or(Value::Null),
        effect,
    };

    let report = wake_tick(
        &Tick {
            meta,
            state,
            config: config_of(&root),
            now_ms,
            marker: MARKER,
            removing,
        },
        &world,
        &mut acts,
    );

    report
        .logs
        .iter()
        .for_each(|line| tracing::warn!("watch: {line}"));

    report
}
