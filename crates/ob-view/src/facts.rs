//! What the meta directory files say of one workspace, as `ob-state` facts. A missing or misshapen file leaves its
//! facts absent.

use serde_json::Value;
use std::fs;
use std::path::Path;

use ob_proto::agent::AgentState;
use ob_proto::gui::PrStatus;
use ob_state::{AgentFacts, CheckFacts, Facts, Marks, PhaseFacts, PrFacts, WatchFacts};
use serde::Deserialize;

use crate::caches;
use crate::sidebar::{AgentIn, StateIn};

/// Only its owner writes a ticket, so only these fields are read.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ticket {
    #[serde(default)]
    pid: u32,
    #[serde(default)]
    ws: String,
    #[serde(default)]
    command: String,
    queued_at_ms: i64,
    #[serde(default)]
    running_since_ms: Option<i64>,
    #[serde(default)]
    kind: Option<String>,
}

/// `<meta>/phase/<ws>.json`.
#[derive(Debug, Deserialize)]
struct PhaseFile {
    phase: String,
}

fn agent_facts(agent: Option<&AgentIn>) -> Option<AgentFacts> {
    let file = agent?;

    Some(AgentFacts {
        state: match file.state {
            AgentState::Idle => "idle",
            AgentState::Busy => "busy",
            AgentState::Done => "done",
            AgentState::Bg => "bg",
            AgentState::Waiting => "waiting",
            AgentState::Login => "login",
            AgentState::End => "end",
            AgentState::Empty | AgentState::Unrecognized(_) => "empty",
        }
        .to_owned(),
        tool: file.tool.clone(),
        action: file.action.clone(),
        unsaved: false,
    })
}

fn phase_facts(meta: &Path, ws: &str) -> Option<PhaseFacts> {
    let text = fs::read_to_string(meta.join("phase").join(format!("{ws}.json"))).ok()?;
    let file: PhaseFile = serde_json::from_str(&text).ok()?;

    Some(PhaseFacts {
        phase: file.phase,
        findings: None,
    })
}

/// Oldest first; earlier ones are ahead of a queued one.
fn check_facts(meta: &Path, ws: &str, alive: &dyn Fn(u32) -> bool) -> Vec<CheckFacts> {
    let Ok(entries) = fs::read_dir(meta.join("check-queue")) else {
        return Vec::new();
    };
    let mut tickets: Vec<Ticket> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<Ticket>(&text).ok())
        // a killed check leaves its ticket behind until another check prunes it
        .filter(|ticket| alive(ticket.pid))
        .collect();

    tickets.sort_by_key(|ticket| ticket.queued_at_ms);

    let mut ahead: u32 = 0;
    let mut mine = Vec::new();

    for ticket in &tickets {
        let running = ticket.running_since_ms.is_some();

        if ticket.ws == ws {
            mine.push(CheckFacts {
                status: if running { "running" } else { "queued" }.to_owned(),
                ahead,
                group: ticket.command.split_whitespace().next().map(str::to_owned),
                command: ticket.command.clone(),
                running_since_ms: ticket.running_since_ms,
                kind: ticket.kind.clone(),
            });
        }

        ahead = ahead.saturating_add(1);
    }

    mine
}

/// From the first PR of the top cache.
fn pr_facts(held: Option<&Value>, ws: &str) -> Option<PrFacts> {
    let cache = caches::top(held, ws).cache;
    let link = cache.links.into_iter().find(|link| link.pr.is_some())?;
    let pr = link.pr?;
    let status = link.status.unwrap_or(PrStatus::Unknown);
    let mut facts = PrFacts {
        state: "OPEN".to_owned(),
        draft: pr.draft,
        decision: pr.decision,
        ..PrFacts::default()
    };

    match status {
        PrStatus::Merged => "MERGED".clone_into(&mut facts.state),
        PrStatus::Closed => "CLOSED".clone_into(&mut facts.state),
        PrStatus::Failing => facts.ci = Some("failure".to_owned()),
        PrStatus::Conflict => facts.mergeable = Some("CONFLICTING".to_owned()),
        PrStatus::Pending => facts.ci = Some("pending".to_owned()),
        PrStatus::Mergeable => {
            facts.ci = Some("success".to_owned());
            facts.merge_state = Some("CLEAN".to_owned());
        }
        PrStatus::Blocked | PrStatus::Unknown => {}
    }

    // checks still running: the PR waits on them before its conflict or failure is anyone's to fix
    if matches!(status, PrStatus::Failing | PrStatus::Conflict) && pr.checks_pending == Some(true) {
        facts.ci = Some("pending".to_owned());
    }

    if pr.behind == Some(true) {
        facts.merge_state = Some("BEHIND".to_owned());
    }

    Some(facts)
}

fn watch_facts(state: &StateIn, ws: &str) -> Option<WatchFacts> {
    let entry = state.watching.iter().find(|(_, entry)| entry.ws == ws)?;
    let (key, watched) = entry;
    let stuck = state.nudges.values().any(|nudge| {
        nudge.flagged.is_some() && nudge.prs.iter().any(|pr| pr.eq_ignore_ascii_case(key))
    });
    let mark = if watched.paused.is_some() {
        "paused"
    } else if stuck {
        "stuck"
    } else {
        "watching"
    };

    Some(WatchFacts {
        mark: mark.to_owned(),
        what: None,
    })
}

/// What a card needs beyond the files: how many requests of the workspace await an answer, and the pid probe.
#[derive(Clone, Copy)]
pub(crate) struct Live<'a> {
    pub requests: u32,
    pub alive: &'a dyn Fn(u32) -> bool,
    pub held: Option<&'a Value>,
}

/// `requests` counts requests awaiting an answer.
#[must_use]
pub(crate) fn gather(
    meta: &Path,
    ws: &str,
    agent: Option<&AgentIn>,
    state: &StateIn,
    live: Live<'_>,
) -> Facts {
    Facts {
        agent: agent_facts(agent),
        phase: phase_facts(meta, ws),
        checks: check_facts(meta, ws, live.alive),
        pr: pr_facts(live.held, ws),
        watch: watch_facts(state, ws),
        marks: Marks {
            requests: live.requests,
            ..Marks::default()
        },
        layers_open: 0,
    }
}
