//! What a card reads of the hook's files under `<meta>`: the agent's state, the context gauge, the last turn and running tooling (`readAgentDetail`,
//! `readGauge`, `readReceipt`, `readTooling` and `entryFor` of `src/agent-state.ts`, `src/gauge.ts` and `src/sidebar.ts`).

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ob_sidebar::{
    AgentWorld, CardInputs, CardSource, Entry, Gauge, HostError, Receipt, Section, TabBadge,
    entry_for, gauge_of, parse_agent_detail, pending_proposals, receipt_of, tooling_running,
};
use serde_json::Value;

/// A subagent marker older than this is a leak: its stop never came.
const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

/// The clock, in epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;
/// Whether a recorded background pid still runs.
type Alive<'a> = dyn Fn(f64) -> bool + 'a;

/// Reads the hook's files of every workspace under one meta folder.
pub struct AgentCards<'a> {
    meta: PathBuf,
    now_ms: Box<Clock<'a>>,
    alive: Box<Alive<'a>>,
}

impl std::fmt::Debug for AgentCards<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("AgentCards")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

fn json_at(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The ages of the files in `dir`, in ms before `now`; none for a folder that is not there.
fn ages(dir: &Path, now: f64) -> Vec<f64> {
    let Ok(found) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    found
        .filter_map(Result::ok)
        .filter_map(|item| {
            item.metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()
        })
        .map(|since| since.as_secs_f64().mul_add(-1000.0, now))
        .collect()
}

impl<'a> AgentCards<'a> {
    #[must_use]
    pub fn new(meta: PathBuf, now_ms: Box<Clock<'a>>, alive: Box<Alive<'a>>) -> Self {
        Self {
            meta,
            now_ms,
            alive,
        }
    }

    fn agent(&self, name: &str) -> PathBuf {
        self.meta.join("agent").join(name)
    }

    /// The card of `tab`, with the badge its tab carries.
    #[must_use]
    pub fn card(
        &self,
        tab: &str,
        section: Section,
        label: &str,
        badge: Option<&TabBadge>,
    ) -> Entry {
        let now = (self.now_ms)();
        let running = ages(&self.agent(&format!("{tab}.sub")), now)
            .iter()
            .filter(|age| **age < SUBAGENT_MAX_MS)
            .count();
        let world = AgentWorld {
            now,
            subagents: u64::try_from(running).unwrap_or(u64::MAX),
            alive: &self.alive,
        };
        let detail = json_at(&self.agent(&format!("{tab}.json")))
            .and_then(|raw| parse_agent_detail(&raw, &world));
        let proposals = json_at(&self.meta.join("propose").join(format!("{tab}.json")))
            .map_or(0, |batch| pending_proposals(&batch));

        entry_for(
            tab,
            section,
            label,
            &CardInputs {
                detail: detail.as_ref(),
                proposals: u64::try_from(proposals).unwrap_or(u64::MAX),
                badge,
            },
        )
    }

    /// The last finished turn of `ws`; none while no turn has finished since the last prompt.
    #[must_use]
    pub fn receipt(&self, ws: &str) -> Option<Receipt> {
        receipt_of(&json_at(&self.agent(&format!("{ws}.turn.json")))?)
    }
}

impl CardSource for AgentCards<'_> {
    fn entry_for(&self, tab: &str, section: Section, label: &str) -> Result<Entry, HostError> {
        Ok(self.card(tab, section, label, None))
    }

    fn gauge(&self, ws: &str) -> Result<Option<Gauge>, HostError> {
        let Some(context) = json_at(&self.meta.join("context").join(format!("{ws}.json"))) else {
            return Ok(None);
        };

        Ok(gauge_of(
            &context,
            json_at(&self.agent(&format!("{ws}.turn.json"))).as_ref(),
            (self.now_ms)(),
        ))
    }

    fn tooling(&self, ws: &str) -> Result<bool, HostError> {
        Ok(tooling_running(&ages(
            &self.agent(&format!("{ws}.tooling")),
            (self.now_ms)(),
        )))
    }
}
