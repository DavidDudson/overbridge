//! The files behind `GET /view/<path>`, read into the inputs of the builders.
//!
//! Those are `state.json`, the agent files, the turn receipts and ring, and the request store (`src/gui-views-run.ts`).
//! The clock and the pid probe are injected.

use std::fs;
use std::path::Path;

use ob_proto::agent::TurnSummary;
use ob_proto::gui::{PrRow, RequestRow, WorkRow, Worklist};
use ob_request::{Kind, Status, Store};
use serde_json::{Map, Value, json};

use crate::sidebar::{self, AgentIn, AgentInput, StateIn};
use crate::{Ordered, prs, requests, top, turns, worklist};

/// A running-subagent marker older than this is a leak (`SUBAGENT_MAX_MS`).
const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

/// An `action` older than this is a call whose end the hook never saw (`ACTION_MAX_MS`).
const ACTION_MAX_MS: f64 = 30.0 * 60_000.0;

const AGENT_STATES: [&str; 7] = ["empty", "idle", "busy", "done", "bg", "waiting", "end"];

/// Why a view could not be built.
#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    #[error("no view {0}")]
    NoView(String),
    #[error("no workspace {0}")]
    NoWorkspace(String),
    #[error("state.json: {0}")]
    State(String),
}

/// The clock and process probe a read needs.
#[derive(Clone, Copy)]
pub struct Probe<'a> {
    /// Epoch milliseconds.
    pub now_ms: u64,
    /// Whether a process with this pid exists.
    pub alive: &'a dyn Fn(u32) -> bool,
}

impl std::fmt::Debug for Probe<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Probe")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

impl Probe<'_> {
    /// The clock as the milliseconds the agent files are written in.
    fn now_f64(&self) -> f64 {
        self.now_ms.to_string().parse().unwrap_or(0.0)
    }
}

/// `NAME_RE` of `src/paths.ts`: a workspace name.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

/// `TOOL_NAME`: `^[\w.:-]{1,64}$`.
fn is_tool_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | ':' | '-'))
}

/// `GOAL_TEXT`: `^[A-Za-z][A-Za-z ]{0,31}$`.
fn is_goal(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && text.chars().count() <= 32
        && chars.all(|next| next.is_ascii_alphabetic() || next == ' ')
}

fn stale_ms(state: &str) -> f64 {
    match state {
        "busy" => 600_000.0,
        "end" => f64::INFINITY,
        _ => 86_400_000.0,
    }
}

fn finite(raw: &Map<String, Value>, key: &str) -> Option<f64> {
    raw.get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

fn text<'a>(raw: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    raw.get(key).and_then(Value::as_str)
}

fn running_subagents(meta: &Path, ws: &str, now: f64) -> usize {
    let Ok(dir) = fs::read_dir(meta.join("agent").join(format!("{ws}.sub"))) else {
        return 0;
    };

    dir.filter_map(Result::ok)
        .filter(|entry| {
            entry
                .metadata()
                .and_then(|data| data.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|since| {
                    let modified_ms = since.as_secs_f64() * 1000.0;

                    now - modified_ms < SUBAGENT_MAX_MS
                })
        })
        .count()
}

/// `readAgentDetail`: the agent file of `ws` as the sidebar shows it, none when it is missing, unreadable, unknown or stale.
#[must_use]
fn agent_detail(meta: &Path, ws: &str, probe: Probe<'_>) -> Option<AgentIn> {
    let raw: Value = serde_json::from_str(
        &fs::read_to_string(meta.join("agent").join(format!("{ws}.json"))).ok()?,
    )
    .ok()?;
    let raw = raw.as_object()?;
    let known = AGENT_STATES
        .iter()
        .find(|name| text(raw, "state") == Some(**name))?;
    let subagents = running_subagents(meta, ws, probe.now_f64());
    let live_bg = raw.get("bg").and_then(Value::as_array).map_or(0, |pids| {
        pids.iter()
            .filter(|pid| {
                pid.as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .is_some_and(probe.alive)
            })
            .count()
    });

    if let Some(at) = finite(raw, "at")
        && probe.now_f64() - at > stale_ms(known)
        && !(*known == "busy" && subagents > 0)
    {
        return None;
    }

    let state = if *known == "done" && (subagents > 0 || live_bg > 0) {
        "bg"
    } else {
        known
    };

    serde_json::from_value(Value::Object(fields(
        raw,
        state,
        (*known == "waiting", state != *known),
        probe.now_f64(),
    )))
    .ok()
}

/// The fields of an agent record that are well formed and not stale.
fn fields(
    raw: &Map<String, Value>,
    state: &str,
    kind: (bool, bool),
    now_ms: f64,
) -> Map<String, Value> {
    let since = finite(raw, "since").or_else(|| finite(raw, "at"));
    let action_since = finite(raw, "actionSince");
    let action = text(raw, "action").filter(|name| {
        is_tool_name(name) && action_since.is_none_or(|began| now_ms - began < ACTION_MAX_MS)
    });
    let mut out = Map::new();

    out.insert("state".to_owned(), json!(state));
    if let Some(began) = since.and_then(whole) {
        out.insert("since".to_owned(), json!(began));
    }
    let (waiting, promoted) = kind;

    if !promoted && let Some(reason) = text(raw, "reason") {
        out.insert("reason".to_owned(), json!(reason));
    }
    if waiting && let Some(tool) = text(raw, "tool").filter(|name| is_tool_name(name)) {
        out.insert("tool".to_owned(), json!(tool));
    }
    if let Some(goal) = text(raw, "goal").filter(|name| is_goal(name)) {
        out.insert("goal".to_owned(), json!(goal));
    }
    if let Some(action) = action {
        out.insert("action".to_owned(), json!(action));
        if let Some(began) = action_since.and_then(whole) {
            out.insert("actionSince".to_owned(), json!(began));
        }
    }

    out
}

/// A whole, non-negative millisecond count.
fn whole(number: f64) -> Option<u64> {
    (number >= 0.0 && number.fract() == 0.0 && number < 9_007_199_254_740_992.0)
        .then(|| format!("{number:.0}").parse().ok())
        .flatten()
}

/// `readTurn`: the last turn's receipt, the numeric keys it names.
fn turn_summary(meta: &Path, ws: &str) -> Option<TurnSummary> {
    let raw: Value = serde_json::from_str(
        &fs::read_to_string(meta.join("agent").join(format!("{ws}.turn.json"))).ok()?,
    )
    .ok()?;
    let mut out = Map::new();

    if let Some(file) = raw.as_object() {
        for key in ["startedAt", "endedAt", "edits", "errors", "compactedAt"] {
            if let Some(number) = finite(file, key).and_then(whole) {
                out.insert(key.to_owned(), json!(number));
            }
        }
    }

    serde_json::from_value(Value::Object(out)).ok()
}

/// `readState`: a missing file is no workspaces.
fn state(meta: &Path) -> Result<Value, ViewError> {
    match fs::read_to_string(meta.join("state.json")) {
        Ok(body) => serde_json::from_str(&body).map_err(|err| ViewError::State(err.to_string())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(json!({ "version": 1, "workspaces": {} }))
        }
        Err(err) => Err(ViewError::State(err.to_string())),
    }
}

fn model<Out: serde::Serialize>(made: &Out) -> Result<Value, ViewError> {
    serde_json::to_value(made).map_err(|err| ViewError::State(err.to_string()))
}

fn requests_view(meta: &Path, now: u64) -> Result<Value, ViewError> {
    let mut waiting: Vec<_> = Store::new(meta)
        .list()
        .into_iter()
        .filter(|record| {
            matches!(
                record.effective_status(now),
                Status::Pending | Status::Manual
            )
        })
        .collect();

    waiting.sort_by_key(|record| record.created_at);

    let rows = waiting
        .iter()
        .map(|record| {
            let mut row = json!({
                "id": record.id, "ws": record.ws, "argv": record.argv, "cwd": record.cwd, "why": record.why,
                "tainted": record.tainted, "taint": record.taint, "createdAt": record.created_at,
                "expiresAt": record.expires_at, "status": record.status.word(), "digest": record.digest,
            });

            if let (Some(Kind::Permission), Some(fields)) = (record.kind, row.as_object_mut()) {
                fields.insert("kind".to_owned(), json!("permission"));
            }

            serde_json::from_value::<RequestRow>(row).map_err(|err| ViewError::State(err.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;

    model(&requests::requests(requests::Input { rows }))
}

/// `readTopCache`: the workspace's cache, the empty one when the file is missing, unreadable or not a cache.
fn top_cache(meta: &Path, ws: &str) -> top::Cache {
    fs::read_to_string(meta.join("top").join(format!("{ws}.json")))
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_else(|| top::Cache {
            at: 0,
            headline: None,
            title: None,
            links: Vec::new(),
            buttons: Ordered::default(),
            message: None,
        })
}

/// The elements of `list` that read as `Row`, the rest dropped (`isWorkRow` is a filter, not a failure).
fn rows_of<Row: serde::de::DeserializeOwned>(raw: &Value, key: &str) -> Option<Vec<Row>> {
    raw.get(key).and_then(Value::as_array).map(|list| {
        list.iter()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect()
    })
}

/// A cache file's `at`, zero when it is not a whole count.
fn cache_at(raw: &Value) -> u64 {
    raw.get("at").and_then(Value::as_u64).unwrap_or(0)
}

fn read_cache(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// `readWorklist`: `worklist.json`, an empty list when it is missing, unreadable or not a cache.
fn worklist_cache(meta: &Path) -> Worklist {
    let empty = Worklist {
        at: 0,
        rows: Vec::new(),
        notes: Vec::new(),
    };
    let Some(raw) = read_cache(&meta.join("worklist.json")) else {
        return empty;
    };
    let (Some(rows), Some(notes)) = (
        rows_of::<WorkRow>(&raw, "rows"),
        raw.get("notes").and_then(Value::as_array),
    ) else {
        return empty;
    };

    Worklist {
        at: cache_at(&raw),
        rows,
        notes: notes
            .iter()
            .filter_map(|note| note.as_str().map(str::to_owned))
            .collect(),
    }
}

/// `readPrList`: `prlist-<kind>.json`, an empty list when it is missing or unreadable.
fn pr_list(meta: &Path, kind: &str) -> prs::Input {
    let raw = read_cache(&meta.join(format!("prlist-{kind}.json")));

    prs::Input {
        kind: kind.to_owned(),
        at: raw.as_ref().map_or(0, cache_at),
        rows: raw
            .as_ref()
            .and_then(|cache| rows_of::<PrRow>(cache, "rows"))
            .unwrap_or_default(),
    }
}

/// The model of `path` (`sidebar`, `agent/<ws>`, `turns/<ws>`, `requests`, `top/<ws>`, `worklist`, `prs/prs`, `prs/reviews`) over the files under `meta`, as `GET /view/<path>` serves it.
///
/// # Errors
///
/// `NoView` for an unknown view, a bad name or an argument a view does not take; `NoWorkspace` for a workspace not in
/// `state.json`; `State` for a `state.json` that does not parse or a record that does not read.
pub fn view(meta: &Path, path: &str, probe: Probe<'_>) -> Result<Value, ViewError> {
    let mut parts = path.split('/');
    let (name, arg, extra) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
    let no_view = || ViewError::NoView(path.to_owned());

    if extra.is_some() {
        return Err(no_view());
    }

    let for_ws = || -> Result<String, ViewError> {
        let ws = arg.filter(|ws| is_name(ws)).ok_or_else(no_view)?;
        let read: StateIn = serde_json::from_value(state(meta)?)
            .map_err(|err| ViewError::State(err.to_string()))?;
        let known = read.workspaces.iter().any(|(name, _)| name == ws);

        if known {
            Ok(ws.to_owned())
        } else {
            Err(ViewError::NoWorkspace(ws.to_owned()))
        }
    };

    match (name, arg) {
        ("sidebar", None) => {
            let read: StateIn = serde_json::from_value(state(meta)?)
                .map_err(|err| ViewError::State(err.to_string()))?;
            let names: Vec<String> = read
                .workspaces
                .iter()
                .map(|(ws, _)| ws.to_owned())
                .collect();
            let agents = names
                .iter()
                .filter_map(|ws| agent_detail(meta, ws, probe).map(|agent| (ws.clone(), agent)))
                .collect();
            let turns = names
                .iter()
                .filter_map(|ws| turn_summary(meta, ws).map(|turn| (ws.clone(), turn)))
                .collect();

            model(&sidebar::sidebar(&sidebar::Input {
                state: read,
                agents,
                turns,
            }))
        }
        ("agent", _) => {
            let ws = for_ws()?;

            model(&sidebar::agent(AgentInput {
                agent: agent_detail(meta, &ws, probe),
                turn: turn_summary(meta, &ws),
                ws,
            }))
        }
        ("turns", _) => {
            let ws = for_ws()?;
            let ring = serde_json::from_value(ob_turn::ring::json(&ob_turn::ring::read(meta, &ws)))
                .map_err(|err| ViewError::State(err.to_string()))?;

            model(&turns::turns(turns::Input { ws, ring }))
        }
        ("requests", None) => requests_view(meta, probe.now_ms),
        ("top", _) => {
            let ws = for_ws()?;
            let cache = top_cache(meta, &ws);

            model(&top::top(top::Input { ws, cache }))
        }
        ("worklist", None) => model(&worklist::worklist(worklist::Input {
            cache: worklist_cache(meta),
        })),
        ("prs", Some(kind @ ("prs" | "reviews"))) => model(&prs::prs(pr_list(meta, kind))),
        _ => Err(no_view()),
    }
}
