//! The files behind `GET /view/<path>`, read into the inputs of the builders; the clock and pid probe are injected.

use ob_shellview::Vocabulary;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ob_fs::outcome::EndStep;
use ob_ids::GithubRepo;
use ob_prlist::Bots;
use ob_proto::agent::TurnSummary;
use ob_proto::gui::{
    BrowserCard, CheckKind, Component, Components, ContextUse, FeedbackCounts, Figure,
    FinishedRestart, GroupLook, RequestRow, RequestScript, SidebarDecorator, StateCheck,
};
use ob_proto::state_view::{self, StateError, Workspaces};
use ob_request::{Kind, Record, Status, Store, shown};
use ob_section::Section as _;
use ob_shellview::check_kind;
use ob_state::{Group, Headline, KindWords, Registry, StateSection, StepFacts};
use serde::Deserialize as _;
use serde_json::{Map, Value, json};

use crate::hold::Holds;
use crate::restart;
use crate::sidebar::{self, AgentIn, AgentInput, CheckIn, ClaimIn, StateIn, TopIn, WorkspaceIn};
use crate::{
    Ordered, armada_summary, armadas, automation, caches, components, cost, departures, facts,
    feedback, find, finished, held, inbox, labels, progress, proposals, prs, reading, releases,
    repos, requests, script, state as card, steps, tasks, top, turns, work_index, worklist,
};
use ob_state::{Gauge, gauge_of};

const ORCHESTRATOR: &str = "@root";

/// How far back the Audit screen's filter choices look.
const RECENT_ENTRIES: usize = 500;

const SCRIPT_MAX_BYTES: u64 = 64 * 1024;

/// A captured transcript past this is linked, not shown in place.
const MAX_SHOWN_BYTES: u64 = 32 * 1024;

/// A subagent marker older than this is a leak.
const SUBAGENT_MAX_MS: u64 = 6 * 3_600_000;

/// An older `action` is a call whose end the hook never saw.
const ACTION_MAX_MS: u64 = 30 * 60_000;

const AGENT_STATES: [&str; 8] = [
    "empty", "idle", "busy", "done", "bg", "waiting", "login", "end",
];

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BuildRecord {
    pid: Option<u32>,
    version: Option<String>,
    build_time: Option<Figure>,
}

impl BuildRecord {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
    }

    fn named(self, name: &str) -> Component {
        Component {
            name: name.to_owned(),
            version: self.version,
            build_time: self.build_time,
            started_at_ms: None,
        }
    }
}

fn files_with<'a>(dir: &Path, extension: &'a str) -> impl Iterator<Item = (String, PathBuf)> + 'a {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(move |entry| {
            let path = entry.path();
            let stem = path.file_stem()?.to_str()?.to_owned();
            (path.extension()?.to_str()? == extension).then_some((stem, path))
        })
}

/// A datagram connect tells a bound stream socket from a stale file without attaching to it.
fn listening(sock: &Path) -> bool {
    let gone = [ErrorKind::ConnectionRefused, ErrorKind::NotFound];
    UnixDatagram::unbound().is_ok_and(|probe| {
        probe
            .connect(sock)
            .map_or_else(|error| !gone.contains(&error.kind()), |()| true)
    })
}

/// A record with no version comes from a build that wrote none.
#[must_use]
pub fn components(meta: &Path, server: Component, alive: &dyn Fn(u32) -> bool) -> Components {
    let live = |record: &BuildRecord| record.pid.is_some_and(alive);
    let mcp = files_with(&meta.join("agent"), "mcp")
        .filter_map(|(ws, path)| {
            BuildRecord::read(&path)
                .filter(live)
                .map(|record| record.named(&ws))
        })
        .collect();
    let dir = meta.join("holders");
    let holders = files_with(&dir, "id")
        .filter_map(|(stem, path)| {
            let session = fs::read_to_string(path).ok()?;
            BuildRecord::read(&dir.join(format!("{stem}.ver"))).map_or_else(
                || {
                    listening(&dir.join(format!("{stem}.sock")))
                        .then(|| BuildRecord::default().named(&session))
                },
                |record| live(&record).then(|| record.named(&session)),
            )
        })
        .collect();

    components::components(server, mcp, holders)
}

#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    #[error("no view {0}")]
    NoView(String),
    #[error("no workspace {0}")]
    NoWorkspace(String),
    #[error("state.json: {0}")]
    State(String),
}

impl From<StateError> for ViewError {
    fn from(fault: StateError) -> Self {
        // the variant writes the file name itself
        Self::State(
            fault
                .to_string()
                .trim_start_matches("state.json: ")
                .to_owned(),
        )
    }
}

#[derive(Clone, Copy)]
pub struct Probe<'a> {
    /// Epoch ms.
    pub now_ms: u64,
    pub alive: &'a dyn Fn(u32) -> bool,
}

impl std::fmt::Debug for Probe<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Probe")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

/// Regex `^[\w.:-]{1,64}$`.
fn is_tool_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | ':' | '-'))
}

/// Regex `^[A-Za-z][A-Za-z ]{0,31}$`.
fn is_goal(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && text.chars().count() <= 32
        && chars.all(|next| next.is_ascii_alphabetic() || next == ' ')
}

fn stale_ms(state: &str) -> u64 {
    match state {
        "busy" => 600_000,
        "end" | "login" => u64::MAX,
        _ => 86_400_000,
    }
}

/// Whole, non-negative.
fn millis(raw: &Map<String, Value>, key: &str) -> Option<u64> {
    raw.get(key).and_then(Value::as_u64)
}

fn text<'a>(raw: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    raw.get(key).and_then(Value::as_str)
}

fn running_subagents(meta: &Path, ws: &str, now: u64) -> usize {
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
                    let modified_ms = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);

                    now.saturating_sub(modified_ms) < SUBAGENT_MAX_MS
                })
        })
        .count()
}

/// The live browser panel, from the `overbridge browser open` record under the workspaces folder (meta's parent).
fn browser_card(meta: &Path, ws: &str, alive: &dyn Fn(u32) -> bool) -> Option<BrowserCard> {
    let (repo, record) = ob_apps::open_browser(meta.parent()?, ws, alive)?;

    Some(BrowserCard {
        repo,
        pid: record.pid,
        started_at_ms: record.started_at_ms,
    })
}

/// None when missing, unreadable, unknown or stale.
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
    let subagents = running_subagents(meta, ws, probe.now_ms);
    let live_bg = raw.get("bg").and_then(Value::as_array).map_or(0, |pids| {
        pids.iter()
            .filter(|pid| {
                pid.as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .is_some_and(probe.alive)
            })
            .count()
    });

    if let Some(at) = millis(raw, "at")
        && probe.now_ms.saturating_sub(at) > stale_ms(known)
        && !(*known == "busy" && subagents > 0)
    {
        return None;
    }

    // Running subagents are Claude working; a background shell alone is not.
    let state = if *known == "done" && subagents > 0 {
        "busy"
    } else if *known == "done" && live_bg > 0 {
        "bg"
    } else {
        known
    };

    serde_json::from_value(Value::Object(fields(
        raw,
        state,
        (*known == "waiting", state != *known),
        probe.now_ms,
    )))
    .ok()
}

/// Only well-formed, unstale fields.
fn fields(
    raw: &Map<String, Value>,
    state: &str,
    kind: (bool, bool),
    now_ms: u64,
) -> Map<String, Value> {
    let since = millis(raw, "since").or_else(|| millis(raw, "at"));
    let action_since = millis(raw, "actionSince");
    let action = text(raw, "action").filter(|name| {
        is_tool_name(name)
            && action_since.is_none_or(|began| now_ms.saturating_sub(began) < ACTION_MAX_MS)
    });
    let mut out = Map::new();

    out.insert("state".to_owned(), json!(state));
    if let Some(began) = since {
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
        if let Some(began) = action_since {
            out.insert("actionSince".to_owned(), json!(began));
        }
    }

    out
}

/// History records from the oldest turn's start; non-JSON lines are skipped.
fn history_since(meta: &Path, ws: &str, since: Option<u64>) -> Vec<Value> {
    let Some(since) = since else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(ob_turn::timeline::history_file(meta, ws)) else {
        return Vec::new();
    };

    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record["at"].as_u64().is_some_and(|at| at >= since))
        .collect()
}

/// The last turn's receipt, only its numeric keys.
fn turn_summary(meta: &Path, ws: &str) -> Option<TurnSummary> {
    let raw: Value = serde_json::from_str(
        &fs::read_to_string(meta.join("agent").join(format!("{ws}.turn.json"))).ok()?,
    )
    .ok()?;
    let mut out = Map::new();

    if let Some(file) = raw.as_object() {
        for key in ["startedAt", "endedAt", "edits", "errors", "compactedAt"] {
            if let Some(number) = millis(file, key) {
                out.insert(key.to_owned(), json!(number));
            }
        }
    }

    serde_json::from_value(Value::Object(out)).ok()
}

fn json_file(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

fn top_in(held: &Value) -> Option<TopIn> {
    TopIn::deserialize(held).ok()
}

/// None once stale.
fn context_of(meta: &Path, ws: &str, now_ms: u64) -> Option<Gauge> {
    let context = json_file(&meta.join("context").join(format!("{ws}.json")))?;
    let turn = json_file(&meta.join("agent").join(format!("{ws}.turn.json")));

    gauge_of(&context, turn.as_ref(), Value::from(now_ms).as_f64()?)
}

/// Every armada file, by name. A missing folder is none; an unreadable or misshapen file is left out.
fn stored_armadas(meta: &Path) -> Vec<armadas::Stored> {
    armada_records(&meta.join("armada"))
}

fn armada_records(folder: &Path) -> Vec<armadas::Stored> {
    armada_files(folder)
        .into_iter()
        .filter_map(|(_, read)| read.ok())
        .collect()
}

/// Each armada file under its name: what it holds, or why it could not be read.
fn armada_files(folder: &Path) -> Vec<(String, Result<armadas::Stored, String>)> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();

    // by name: `night-2.json` sorts before `night.json` as a path
    files.sort_by(|left, right| left.file_stem().cmp(&right.file_stem()));
    files
        .into_iter()
        .map(|path| {
            let name = path
                .file_stem()
                .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
            let read = fs::read_to_string(&path)
                .map_err(|err| err.to_string())
                .and_then(|body| serde_json::from_str(&body).map_err(|err| err.to_string()))
                .map_err(|why| format!("{}: {why}", path.display()));

            (name, read)
        })
        .collect()
}

fn armadas_view(meta: &Path) -> armadas::Input {
    let folder = meta.join("armada");
    let (read, unreadable): (Vec<_>, Vec<_>) = armada_files(&folder)
        .into_iter()
        .partition(|(_, read)| read.is_ok());

    armadas::Input {
        armadas: read.into_iter().filter_map(|(_, read)| read.ok()).collect(),
        closed: armada_records(&folder.join("closed")),
        slugs: meta.parent().map_or_else(BTreeMap::new, repo_slugs),
        unreadable: unreadable
            .into_iter()
            .filter_map(|(name, read)| Some((name, read.err()?)))
            .collect(),
    }
}

/// By repo name, from the registry. A missing or misshapen one gives no PR links.
fn repo_slugs(root: &Path) -> BTreeMap<String, String> {
    registry(root)
        .into_iter()
        .filter_map(|(name, slug)| Some((name, slug?)))
        .collect()
}

fn mains_in(meta: &Path) -> Option<sidebar::MainsIn> {
    fs::read_to_string(meta.join("main-ci.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// The workspaces `start --fix-main` made, by the topic it records.
fn fixes_in(
    meta: &Path,
    repos: &BTreeMap<String, Option<String>>,
) -> Result<BTreeMap<String, String>, ViewError> {
    let state = state(meta)?;
    let records = Workspaces::of(&state)?.all()?;
    let by_topic: BTreeMap<&str, &str> = records
        .iter()
        .filter_map(|record| Some((record.text("topic")?, record.name())))
        .collect();

    Ok(repos
        .keys()
        .filter_map(|repo| {
            let topic = format!("task:{repo}:fix-main-{repo}");

            Some((repo.clone(), (*by_topic.get(topic.as_str())?).to_owned()))
        })
        .collect())
}

fn repos_view(meta: &Path, now: u64) -> Result<repos::Input, ViewError> {
    let registry = meta.parent().map_or_else(BTreeMap::new, registry);

    Ok(repos::Input {
        fixes: fixes_in(meta, &registry)?,
        registry,
        mains: mains_in(meta),
        releases: releases_in(meta),
        now,
    })
}

/// Every registered repo, with its GitHub slug when its URL names one.
#[must_use]
pub fn registry(root: &Path) -> BTreeMap<String, Option<String>> {
    let table: toml::Table = fs::read_to_string(root.join("repos.toml"))
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or_default();

    table
        .get("repos")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .map(|(name, entry)| {
            let slug = entry
                .get("url")
                .and_then(toml::Value::as_str)
                .and_then(|url| url.parse::<GithubRepo>().ok())
                .map(|slug| slug.to_string());

            (name.clone(), slug)
        })
        .collect()
}

/// A missing file is no workspaces.
fn state(meta: &Path) -> Result<Value, ViewError> {
    let found = state_view::read(fs::read_to_string(meta.join("state.json")))?;

    Ok(found.unwrap_or_else(|| json!({ "version": 1, "workspaces": {} })))
}

fn departures_view(meta: &Path) -> Result<Value, ViewError> {
    let input = departures::Input::deserialize(state(meta)?)
        .map_err(|err| ViewError::State(err.to_string()))?;

    model(&departures::departures(&input))
}

fn releases_view(meta: &Path) -> Result<Value, ViewError> {
    let held = fs::read_to_string(meta.join("releases.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();

    model(&releases::releases(held))
}

/// An unreadable record is left out of the list, as any bad row is.
fn automation_view(
    meta: &Path,
    limits: ob_automation::AutomationSection,
    query: &ob_automation::Query,
) -> Result<Value, ViewError> {
    let log = ob_automation::Log::new(meta, limits);
    let page = log.page(query);
    let recent = log.page(&ob_automation::Query {
        limit: Some(RECENT_ENTRIES),
        ..ob_automation::Query::default()
    });
    let live = state_in(meta)?
        .workspaces
        .iter()
        .map(|(name, _)| name.to_owned())
        .collect();

    model(&automation::automation(automation::Input {
        entries: page.entries,
        next: page.next.map(|cursor| cursor.to_string()),
        recent: recent.entries,
        live,
    }))
}

fn releases_in(meta: &Path) -> Option<repos::ReleasesIn> {
    fs::read_to_string(meta.join("unreleased.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// Every outcome record by workspace name.
fn outcomes(meta: &Path) -> BTreeMap<String, ob_fs::outcome::Outcome> {
    fs::read_dir(meta.join("outcomes"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name();
            let ws = name.to_str()?.strip_suffix(".json")?.to_owned();
            let record = ob_fs::outcome::read(meta, &ws).ok()??;

            Some((ws, record))
        })
        .collect()
}

fn labels_view(meta: &Path, tops: &Tops) -> Result<Value, ViewError> {
    let live = tops
        .iter()
        .filter_map(|(ws, cache)| Some((ws.clone(), Headline::deserialize(cache.as_ref()).ok()?)))
        .collect();
    let ended = outcomes(meta)
        .into_iter()
        .map(|(ws, record)| {
            let title = labels::ended_title(&ws, &record);

            (ws, title)
        })
        .collect();

    let present = state_in(meta)?
        .workspaces
        .iter()
        .map(|(name, _)| name.to_owned())
        .collect();

    model(&labels::labels(labels::Input {
        ended,
        present,
        live,
    }))
}

fn work_index_view(meta: &Path, settings: &Settings, now: u64) -> Result<Value, ViewError> {
    let claims = state_in(meta)?
        .workspaces
        .iter()
        .map(|(ws, workspace)| {
            let repos = workspace
                .repos
                .iter()
                .map(|(repo, claim)| {
                    let claim = work_index::Claim {
                        branch: claim.branch.clone(),
                        pr: claim.pr,
                    };

                    (repo.to_owned(), claim)
                })
                .collect();

            (ws.to_owned(), repos)
        })
        .collect();
    let tops = settings
        .tops
        .iter()
        .filter_map(|(ws, held)| Some((ws.clone(), work_index::Top::deserialize(&**held).ok()?)))
        .collect();
    let lineage = json_file(&meta.join("lineage.json"))
        .as_ref()
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, entry)| {
            Some((key.clone(), work_index::Lineage::deserialize(entry).ok()?))
        })
        .collect();

    model(&work_index::work_index(&work_index::Input {
        claims,
        tops,
        lineage,
        records: outcomes(meta),
        worklist: work_index::rows_of(settings.worklist.as_deref()),
        lists: ["prs", "reviews"]
            .iter()
            .map(|kind| work_index::rows_of(settings.lists.get(kind)))
            .collect(),
        repos: registry(meta.parent().unwrap_or(meta)),
        now,
    }))
}

fn finished_list(meta: &Path, now: u64) -> Result<Value, ViewError> {
    let records = outcomes(meta);
    let live = state_in(meta)?
        .workspaces
        .iter()
        .map(|(name, _)| name.to_owned())
        .collect();

    model(&finished::list(&finished::ListInput {
        records,
        live,
        releases: releases_in(meta),
        now,
    }))
}

/// Why `ws` cannot be started again, so far as the record, the claims and Claude Code's folder tell.
fn restart_of(
    meta: &Path,
    ws: &str,
    record: &ob_fs::outcome::Outcome,
    projects: Option<&Path>,
) -> Result<FinishedRestart, ViewError> {
    let state = state_in(meta)?;
    let root = meta.parent().unwrap_or(meta);
    let claims = record
        .end
        .as_ref()
        .and_then(|end| end.restart.as_ref())
        .map_or(&[][..], |held| held.claims.as_slice());
    let conversation =
        projects.map(|projects| restart::has_conversation(projects, root, ws, claims));
    let live = state.workspaces.iter().any(|(name, _)| name == ws);
    let refused = live
        .then(|| "it is running".to_owned())
        .or_else(|| restart::refusal(record, conversation).map(str::to_owned))
        .or_else(|| {
            claims.iter().find_map(|claim| {
                let branch = claim.branch.as_deref()?;
                // a claim covers the whole stack and the issue its branch names
                let stacks = ob_stacks::display_stacks(root, &claim.repo).unwrap_or_default();
                let want = ob_stacks::cover(&stacks, &[Some(branch)], &[claim.pr]);
                let owner = state.workspaces.iter().find_map(|(owner, held)| {
                    let (_, other) = held.repos.iter().find(|(repo, _)| *repo == claim.repo)?;
                    let held = ob_stacks::cover(&stacks, &[other.branch.as_deref()], &[other.pr]);

                    held.overlaps(&want).then(|| owner.to_owned())
                })?;

                Some(restart::claimed(&claim.repo, branch, &owner))
            })
        });

    Ok(FinishedRestart { refused })
}

/// The rows of the cached work list that name a ticket.
fn tickets(worklist: Option<&Value>) -> Vec<finished::Ticket> {
    worklist
        .and_then(|held| held.get("rows")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|row| finished::Ticket::deserialize(row).ok())
        .collect()
}

fn finished_summary(
    meta: &Path,
    ws: &str,
    settings: &Settings,
    now: u64,
) -> Result<Value, ViewError> {
    let missing = || ViewError::NoWorkspace(ws.to_owned());
    let record = Some(ws)
        .filter(|ws| is_name(ws))
        .ok_or_else(missing)
        .and_then(|ws| {
            ob_fs::outcome::read(meta, ws).map_err(|err| ViewError::State(err.to_string()))
        })?
        .ok_or_else(missing)?;
    let texts = record
        .layers
        .values()
        .filter_map(|layer| layer.receipts.as_ref())
        .flatten()
        .flat_map(|receipt| &receipt.files)
        .filter(|file| finished::is_text(file) && is_retained(file))
        .filter_map(|file| {
            let path = meta.join(file);
            let small = fs::metadata(&path).ok()?.len() <= MAX_SHOWN_BYTES;

            small
                .then(|| fs::read_to_string(path).ok())
                .flatten()
                .map(|text| (file.clone(), text))
        })
        .collect();

    let cost = cost::breakdown(
        meta,
        Some(&BTreeSet::from([ws.to_owned()])),
        0.0,
        settings.vocabulary,
    )
    .and_then(|found| found.rows.into_iter().next())
    .map(|found| found.cost);

    let restart = Some(restart_of(
        meta,
        ws,
        &record,
        settings.claude_projects.as_deref(),
    )?);

    model(&finished::summary(&finished::Input {
        restart,
        cost,
        ws: ws.to_owned(),
        meta: meta.display().to_string(),
        record,
        texts,
        releases: releases_in(meta),
        now,
        tickets: tickets(settings.worklist.as_deref()),
    }))
}

/// Whether a record's path stays inside the retained copies.
fn is_retained(file: &str) -> bool {
    let path = Path::new(file);

    path.starts_with("outcomes")
        && path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

/// The open armada `name`, else the last one closed under that name.
fn armada_summary_view(
    meta: &Path,
    name: &str,
    draw: &Draw<'_>,
    probe: Probe<'_>,
) -> Result<Value, ViewError> {
    let missing = || ViewError::State(format!("no armada {name}"));
    let folder = meta.join("armada");
    let name = Some(name)
        .filter(|name| is_name(name))
        .ok_or_else(missing)?;
    let open = armada_files(&folder);
    // a broken open file must not pass the last closed run off as the current one
    if let Some((_, Err(why))) = open.iter().find(|(file, _)| file == name) {
        return Err(ViewError::State(why.clone()));
    }
    let armada = open
        .into_iter()
        .filter_map(|(_, read)| read.ok())
        .find(|armada| armada.name == name)
        .or_else(|| {
            armada_records(&folder.join("closed"))
                .into_iter()
                .filter(|armada| armada.name == name)
                .max_by_key(|armada| armada.closed_at)
        })
        .ok_or_else(missing)?;
    let live: BTreeSet<String> = workspace_names(meta)?.into_iter().collect();
    let names: BTreeSet<String> = armada_summary::used_workspaces(&armada).cloned().collect();
    let cost = cost::breakdown(meta, Some(&names), 0.0, draw.vocabulary).unwrap_or_default();
    let work = armada
        .items
        .iter()
        .filter_map(|item| {
            let until = item.landed_at.or(armada.closed_at);

            Some((item.workspace.clone()?, item.started_at, until))
        })
        .map(|(ws, started, until)| {
            let held = armada_summary::Work {
                record: is_name(&ws)
                    .then(|| ob_fs::outcome::read(meta, &ws).ok().flatten())
                    .flatten(),
                steps: live
                    .contains(&ws)
                    .then(|| live_steps(draw, &ws, probe))
                    .transpose()?,
                tokens: started
                    .and_then(|since| tokens_between(meta, &ws, since, until.unwrap_or(u64::MAX))),
            };

            Ok((ws, held))
        })
        .collect::<Result<_, ViewError>>()?;

    model(&armada_summary::summary(&armada_summary::Input {
        cost,
        armada,
        work,
        slugs: armadas_view(meta).slugs,
        now: draw.now,
    }))
}

/// The steps as the workspace's card draws them.
fn live_steps(draw: &Draw<'_>, ws: &str, probe: Probe<'_>) -> Result<Vec<EndStep>, ViewError> {
    let busy = agent_detail(draw.meta, ws, probe)
        .is_some_and(|file| file.state == ob_proto::agent::AgentState::Busy);
    let drawn = progress::of(
        (draw.bots, draw.meta),
        ws,
        draw.held(ws),
        busy,
        &draw.step_facts(ws)?,
    );

    Ok(serde_json::to_value(drawn)
        .ok()
        .as_ref()
        .and_then(|drawn| drawn.pointer("/steps/list")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|step| EndStep::deserialize(step).ok())
        .collect())
}

/// Input, output and cache tokens of every turn and subagent from `since` to `until`; none with no
/// such record.
fn tokens_between(meta: &Path, ws: &str, since: u64, until: u64) -> Option<u64> {
    history_since(meta, ws, Some(since))
        .iter()
        .filter(|record| record["at"].as_u64().is_some_and(|at| at <= until))
        .filter_map(|record| match record["kind"].as_str()? {
            "usage" => Some(record),
            "subagent" => record.get("usage"),
            _ => None,
        })
        .map(|usage| {
            ["input", "output", "cacheCreate", "cacheRead"]
                .iter()
                .filter_map(|key| usage[*key].as_u64())
                .sum::<u64>()
        })
        .reduce(u64::saturating_add)
}

fn model<Out: serde::Serialize>(made: &Out) -> Result<Value, ViewError> {
    serde_json::to_value(made).map_err(|err| ViewError::State(err.to_string()))
}

fn state_in(meta: &Path) -> Result<StateIn, ViewError> {
    typed(&state(meta)?)
}

/// `state` as the builders read it, each claim through `state_view`.
fn typed(state: &Value) -> Result<StateIn, ViewError> {
    let all = Workspaces::of(state)?;
    // before serde, which rejects a wrong branch or PR without naming it
    all.check()?;
    let read = StateIn::deserialize(state).map_err(|err| ViewError::State(err.to_string()))?;
    let workspaces = read.workspaces.try_map(|name, workspace| {
        let claims = all
            .record(name)?
            .map(state_view::Record::claims)
            .transpose()?
            .unwrap_or_default();
        let repos = claims
            .into_iter()
            .map(|claim| {
                let read = ClaimIn {
                    branch: claim.branch()?.map(str::to_owned),
                    pr: claim.pr()?,
                };

                Ok((claim.repo().to_owned(), read))
            })
            .collect::<Result<Vec<_>, StateError>>()?;

        Ok::<_, StateError>(WorkspaceIn {
            repos: Ordered::unique(repos),
            ..workspace
        })
    })?;

    Ok(StateIn { workspaces, ..read })
}

/// A busy agent turns a failed current stage into a running one.
struct Draw<'a> {
    vocabulary: Option<Vocabulary>,
    bots: Bots,
    look: &'a Registry,
    meta: &'a Path,
    now: u64,
    tops: &'a Tops,
    work: Option<&'a Value>,
    kinds: &'a [KindWords],
    /// `state.json`, read once for every card.
    state: OnceCell<Value>,
    /// Your PR list, held by obd.
    pr_list: Option<&'a Value>,
    /// Its rows, read once for every card.
    prs: OnceCell<Vec<CheckIn>>,
}

impl Draw<'_> {
    fn held(&self, ws: &str) -> Option<&Value> {
        self.tops.get(ws).map(Arc::as_ref)
    }

    fn prs(&self) -> &[CheckIn] {
        self.prs
            .get_or_init(|| caches::sidebar_checks(self.meta, self.pr_list))
    }

    fn step_facts(&self, ws: &str) -> Result<StepFacts, ViewError> {
        let held = if let Some(held) = self.state.get() {
            held
        } else {
            let read = state(self.meta)?;

            self.state.get_or_init(|| read)
        };

        Ok(steps::Sources {
            meta: self.meta,
            ws,
            top: self.held(ws),
            work: self.work,
            state: held,
            kinds: self.kinds,
        }
        .facts()?)
    }
}

fn card_of(
    draw: &Draw<'_>,
    ws: &str,
    agent: Option<&AgentIn>,
    seen: &ob_state::Facts,
) -> Result<ob_proto::gui::StateCard, ViewError> {
    let busy = agent.is_some_and(|file| file.state == ob_proto::agent::AgentState::Busy);
    let mut drawn = card::card(seen, draw.now, draw.look);

    drawn.progress = Some(progress::of(
        (draw.bots, draw.meta),
        ws,
        draw.held(ws),
        busy,
        &draw.step_facts(ws)?,
    ));
    let problems = progress::problems(draw.bots, draw.meta, ws, draw.held(ws), draw.prs());
    drawn.problems = (problems > 0).then(|| u64::from(problems));
    drawn.check = state_check(&seen.checks, draw.vocabulary);
    Ok(drawn)
}

/// The longest-running check, else the longest-queued one. `checks` are oldest first.
fn state_check(
    checks: &[ob_state::CheckFacts],
    vocabulary: Option<Vocabulary>,
) -> Option<StateCheck> {
    let running = checks
        .iter()
        .filter(|check| check.running_since_ms.is_some())
        .min_by_key(|check| check.running_since_ms);
    let shown = running.or_else(|| checks.first())?;

    Some(StateCheck {
        kind: wire_kind(
            shown
                .kind
                .as_deref()
                .and_then(ob_shellview::CheckKind::from_name)
                .or_else(|| vocabulary.map(|words| check_kind(&shown.command, &[], words)))
                .unwrap_or(ob_shellview::CheckKind::Other),
        ),
        running: running.is_some(),
    })
}

const fn wire_kind(kind: ob_shellview::CheckKind) -> CheckKind {
    use ob_shellview::CheckKind as Kind;

    match kind {
        Kind::Test => CheckKind::Test,
        Kind::Lint => CheckKind::Lint,
        Kind::Typecheck => CheckKind::Types,
        Kind::Format => CheckKind::Format,
        Kind::Build => CheckKind::Build,
        Kind::Budget => CheckKind::Budget,
        Kind::Deps => CheckKind::Deps,
        Kind::Visual => CheckKind::Visual,
        Kind::Docs => CheckKind::Docs,
        Kind::Codegen => CheckKind::Codegen,
        Kind::Git => CheckKind::Git,
        Kind::Other => CheckKind::Other,
    }
}

fn waiting_requests(meta: &Path, now: u64) -> BTreeMap<String, u32> {
    let mut counts = BTreeMap::new();

    for record in Store::new(meta).list() {
        if matches!(
            record.effective_status(now),
            Status::Pending | Status::Manual
        ) {
            let count: &mut u32 = counts.entry(record.ws).or_default();

            *count = count.saturating_add(1);
        }
    }

    counts
}

fn held(record: &Record) -> shown::Held {
    if record.kind == Some(Kind::Permission) {
        shown::Held::Permission
    } else if record.status == Status::Manual {
        shown::Held::Sudo
    } else {
        shown::Held::Command
    }
}

fn script_text(path: &Path) -> Option<script::Text> {
    let found = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(SCRIPT_MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;

    (bytes.starts_with(b"#!") || !bytes.contains(&0)).then(|| script::Text {
        body: String::from_utf8_lossy(&bytes).into_owned(),
        cut: found.len() > SCRIPT_MAX_BYTES,
    })
}

fn request_script(meta: &Path, record: &Record) -> Option<RequestScript> {
    let root = meta.parent();
    let path: Vec<PathBuf> = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute() && root.is_none_or(|root| !dir.starts_with(root)))
        .collect();

    script::script(
        &script::Call {
            argv: &record.argv,
            permission: record.kind == Some(Kind::Permission),
            cwd: &record.cwd,
        },
        &script::Files {
            read: &script_text,
            runs: &ob_spawn::is_executable,
            exists: &|path| path.exists(),
            path: &path,
        },
    )
}

/// How long a finished handed command stays listed, so its result can be read.
const HANDED_LINGER_MS: u64 = 10 * 60_000;

fn listed(record: &Record, now: u64) -> bool {
    let handed = record.why_you.is_some();

    match record.effective_status(now) {
        Status::Pending | Status::Manual => true,
        Status::Running => handed,
        Status::Done | Status::Failed | Status::Denied => {
            let ended = record
                .started_at
                .zip(record.ran_ms)
                .map_or(record.decided_at, |(at, ran)| Some(at.saturating_add(ran)));

            handed && ended.is_some_and(|at| now.saturating_sub(at) < HANDED_LINGER_MS)
        }
        Status::Expired | Status::Refused => false,
    }
}

fn handed(record: &Record) -> Option<Value> {
    let why_you = record.why_you.as_deref()?;
    let output = record.output.as_deref().unwrap_or_default();

    Some(json!({
        "whyYou": shown::claim(Some(why_you)),
        "output": shown::output_lines(output),
        "link": shown::link(output),
        "stopped": record.stop,
    }))
}

fn requests_view(meta: &Path, now: u64) -> Result<Value, ViewError> {
    let mut waiting: Vec<_> = Store::new(meta)
        .list()
        .into_iter()
        .filter(|record| listed(record, now))
        .collect();

    waiting.sort_by_key(|record| record.created_at);
    let state = state(meta)?;
    let workspaces = Workspaces::of(&state)?;
    let open_tasks = |ws: &str| -> Result<usize, ViewError> {
        Ok(workspaces
            .record(ws)?
            .and_then(|record| record.fields().get("tasks"))
            .and_then(|tasks| Vec::<ob_proto::state::Task>::deserialize(tasks).ok())
            .map_or(0, |tasks| ob_task::status(ws, &tasks).left.len()))
    };

    let rows = waiting
        .iter()
        .map(|record| {
            let script = request_script(meta, record);
            let mut row = json!({
                "id": record.id, "ws": record.ws, "argv": record.argv, "cwd": record.cwd, "why": record.why,
                "tainted": record.tainted, "taint": record.taint, "createdAt": record.created_at,
                "expiresAt": record.expires_at, "timeoutMs": record.timeout_ms, "status": record.effective_status(now).word(),
                "digest": record.digest,
                "shown": {
                    "heading": shown::heading(record.kind == Some(Kind::Permission)),
                    "argv": shown::argv_lines(&record.argv),
                    "line": record.argv.iter().map(|arg| shown::escape_arg(arg)).collect::<Vec<_>>().join(" "),
                    "cwd": shown::escape_arg(&record.cwd),
                    "ws": shown::escape_arg(&record.ws),
                    "origin": shown::origin_lines(record.tainted, &record.taint),
                    "why": (record.kind != Some(Kind::Permission)).then(|| shown::reason(&record.why)),
                    "reaches": (record.kind != Some(Kind::Permission)).then(|| shown::claim(record.reaches.as_deref())),
                    "undo": (record.kind != Some(Kind::Permission)).then(|| shown::claim(record.undo.as_deref())),
                    "waiting": shown::waiting(held(record), open_tasks(&record.ws)?),
                    "script": script,
                    "handed": handed(record),
                },
            });

            if let (Some(Kind::Permission), Some(fields)) = (record.kind, row.as_object_mut()) {
                fields.insert("kind".to_owned(), json!("permission"));
            }

            serde_json::from_value::<RequestRow>(row).map_err(|err| ViewError::State(err.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let history = workspace_names(meta)?
        .into_iter()
        .map(|ws| requests::History {
            events: request_events(meta, &ws),
            ws,
        })
        .collect();

    model(&requests::requests(requests::Input {
        rows,
        history,
        rules: Vec::new(),
    }))
}

fn workspace_names(meta: &Path) -> Result<Vec<String>, ViewError> {
    let state = state(meta)?;

    Ok(Workspaces::of(&state)?
        .all()?
        .into_iter()
        .map(|record| record.name().to_owned())
        .collect())
}

fn request_events(meta: &Path, ws: &str) -> Vec<requests::Event> {
    let Ok(text) = fs::read_to_string(ob_turn::timeline::history_file(meta, ws)) else {
        return Vec::new();
    };

    text.lines()
        .filter(|line| line.contains(r#""request""#))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record.get("kind").and_then(Value::as_str) == Some("request"))
        .filter_map(|record| serde_json::from_value(record).ok())
        .collect()
}

/// `<meta>/propose`; non-version-1 batches and unreadable rows are left out.
fn proposals_view(meta: &Path) -> Result<Value, ViewError> {
    let mut batches = BTreeMap::new();
    let entries = fs::read_dir(meta.join("propose")).map(Iterator::collect::<Vec<_>>);

    for entry in entries.into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(ws) = name.strip_suffix(".json").filter(|ws| is_name(ws)) else {
            continue;
        };
        let batch = fs::read_to_string(entry.path())
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(|batch| batch.get("v").and_then(Value::as_u64) == Some(1));
        let stored: Vec<proposals::Stored> = batch
            .as_ref()
            .and_then(|batch| batch.get("proposals"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect();

        batches.insert(ws.to_owned(), stored);
    }
    let files = proposed_files(batches.values().flatten());

    model(&proposals::proposals(proposals::Input { batches, files }))
}

/// A larger file is shown as hunks.
const PROPOSED_MAX_BYTES: u64 = 1 << 20;

fn proposed_files<'a>(
    stored: impl Iterator<Item = &'a proposals::Stored>,
) -> BTreeMap<String, proposals::Source> {
    stored
        .filter(|proposal| proposal.is_open() && proposal.kind != "reply")
        .filter_map(|proposal| {
            let dir = proposal.dir.as_deref()?;
            let source = proposed_file(Path::new(dir), &proposal.file)?;

            Some((proposals::path_of(dir, &proposal.file), source))
        })
        .collect()
}

/// None when there is no such file. One that leads out of `dir` is not read.
fn proposed_file(dir: &Path, file: &str) -> Option<proposals::Source> {
    let unreadable = |why: &str| Some(proposals::Source::Unreadable(why.to_owned()));
    let failed = |err: &std::io::Error| unreadable(&format!("the file cannot be read: {err}"));
    let found = match fs::canonicalize(dir.join(file)) {
        Ok(found) => found,
        Err(err) if err.kind() == ErrorKind::NotFound => return None,
        Err(err) => return failed(&err),
    };
    let inside = fs::canonicalize(dir).is_ok_and(|dir| found.starts_with(dir));
    if !inside {
        return unreadable("the file is outside the proposal's folder");
    }
    let meta = match fs::metadata(&found) {
        Ok(meta) => meta,
        Err(err) => return failed(&err),
    };
    if !meta.is_file() {
        return unreadable("the path is not a file");
    }
    if meta.len() > PROPOSED_MAX_BYTES {
        return unreadable("the file is over 1 MiB");
    }

    match fs::read_to_string(found) {
        Ok(text) => Some(proposals::Source::Text(text)),
        Err(err) if err.kind() == ErrorKind::InvalidData => unreadable("the file is not text"),
        Err(err) => failed(&err),
    }
}

/// None when not a review environment.
fn review_env(meta: &Path, ws: &str) -> Result<Option<held::Env>, ViewError> {
    let state = state(meta)?;

    Ok(Workspaces::of(&state)?
        .record(ws)?
        .and_then(|record| record.fields().get("review"))
        .and_then(|review| serde_json::from_value(review.clone()).ok()))
}

fn held_view(meta: &Path, ws: String, reviews: Option<&Value>) -> Result<Value, ViewError> {
    let env = review_env(meta, &ws)?.ok_or_else(|| ViewError::NoWorkspace(ws.clone()))?;
    let file = json_file(&meta.join("review-held").join(format!("{ws}.json")))
        .and_then(|raw| serde_json::from_value(raw).ok());
    let listed = listed_review(reviews, &env);
    let progress = reading::progress(meta, &ws);
    let asks = json_file(&meta.join("review-asks").join(format!("{ws}.json")))
        .and_then(|raw| raw.get("asks")?.as_array().cloned())
        .unwrap_or_default();
    let drafts = json_file(&meta.join("review-drafts").join(format!("{ws}.json")));

    model(&held::held(held::Input {
        asks,
        drafts,
        progress,
        ws,
        env,
        held: file,
        listed,
    }))
}

/// The base branch of the reviewed PR; none unless a review workspace.
///
/// # Errors
///
/// `State` for an unparsable `state.json`.
pub fn review_base(
    meta: &Path,
    ws: &str,
    reviews: Option<&Value>,
) -> Result<Option<String>, ViewError> {
    let Some(env) = review_env(meta, ws)? else {
        return Ok(None);
    };

    Ok(listed_review(reviews, &env).and_then(|listed| listed.base))
}

/// Falls back to the environment's base once the PR left the list.
fn listed_review(reviews: Option<&Value>, env: &held::Env) -> Option<held::Listed> {
    let listed = caches::review_row(reviews, &env.slug, env.pr);
    if listed.as_ref().is_some_and(|row| row.base.is_some()) {
        return listed;
    }
    let Some(base) = env.base.clone() else {
        return listed;
    };
    let mut listed = listed.unwrap_or_default();
    listed.base = Some(base);

    Some(listed)
}

fn find_view(meta: &Path, query: &str, now_ms: u64) -> Result<Value, ViewError> {
    let query = percent_encoding::percent_decode_str(query).decode_utf8_lossy();
    let state = state(meta)?;
    let listed = find::listed(&state)?;
    let events = listed
        .iter()
        .flat_map(|record| {
            let ws = record.name();
            ob_fs::inbox::read(meta, ws)
                .into_iter()
                .map(|event| find::EventIn {
                    ws: ws.to_owned(),
                    category: event.category().to_owned(),
                    id: event.id,
                    summary: event.summary,
                    unread: event.read_at_ms.is_none(),
                })
        })
        .collect();
    let requests = Store::new(meta)
        .list()
        .into_iter()
        .map(|record| find::RequestIn {
            status: record.effective_status(now_ms).word(),
            program: record
                .argv
                .first()
                .and_then(|first| Path::new(first).file_name())
                .map_or_default(|name| name.to_string_lossy().into_owned()),
            ws: record.ws,
            id: record.id,
        })
        .collect();
    let claims = listed
        .iter()
        .map(|record| record.claims())
        .collect::<Result<Vec<_>, _>>()?;
    let stacks = claims
        .iter()
        .flatten()
        .map(|claim| claim.repo())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|repo| {
            let stacks = ob_stacks::display_stacks(meta.parent()?, repo).ok()?;

            Some((repo.to_owned(), stacks))
        })
        .collect();
    let input = find::Input {
        state,
        events,
        requests,
        stacks,
    };

    model(&find::find(&input, &query)?)
}

/// Unreadable task rows are left out.
fn turns_view(meta: &Path, ws: String, now_ms: u64) -> Result<Value, ViewError> {
    let ring: Vec<turns::RingTurnIn> =
        serde_json::from_value(ob_turn::ring::json(&ob_turn::ring::read(meta, &ws)))
            .map_err(|err| ViewError::State(err.to_string()))?;
    let history = history_since(meta, &ws, ring.first().map(|turn| turn.at));
    let context = json_file(&meta.join("context").join(format!("{ws}.json")))
        .and_then(|reading| serde_json::from_value(reading).ok());

    model(&turns::turns(turns::Input {
        ws,
        ring,
        history,
        now: now_ms,
        context,
    }))
}

fn tasks_view(meta: &Path, ws: String) -> Result<Value, ViewError> {
    let state = state(meta)?;
    let rows = Workspaces::of(&state)?
        .record(&ws)?
        .and_then(|record| record.fields().get("tasks")?.as_array());
    let tasks = rows
        .into_iter()
        .flatten()
        .filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect();

    model(&tasks::tasks(&tasks::Input { ws, tasks }))
}

fn feedback_view(meta: &Path, ws: String) -> Result<Value, ViewError> {
    let state = state(meta)?;
    let claims = Workspaces::of(&state)?
        .record(&ws)?
        .map(state_view::Record::claims)
        .transpose()?;
    let repos = claims
        .into_iter()
        .flatten()
        .map(|claim| claim.repo().to_owned())
        .collect();
    let records = ob_findings::feedback::records(meta, &ws);

    model(&feedback::feedback(feedback::Input { ws, repos, records }))
}

/// A stored key as its wire name.
fn named<T: serde::de::DeserializeOwned>(key: String) -> Option<T> {
    serde_json::from_value(Value::String(key)).ok()
}

fn inbox_view(meta: &Path, ws: String, now_ms: u64) -> Result<Value, ViewError> {
    let (held, trimmed) = ob_fs::inbox::read_with_trimmed(meta, &ws);
    let events = held
        .into_iter()
        .map(|event| inbox::EventIn {
            category: event.category().to_owned(),
            id: event.id,
            body: event.body,
            report_path: event.report_path,
            sender: event.sender.and_then(named),
            route: event.route.and_then(named),
            summary: event.summary,
            at_ms: event.at_ms,
            read_at_ms: event.read_at_ms,
            acked_at_ms: event.acked_at_ms,
            superseded_at_ms: event.superseded_at_ms,
            turn_at: event.extra.get("turnAt").and_then(Value::as_u64),
            gave_up_at_ms: event.gave_up_at_ms,
            why: event.why,
        })
        .collect();

    model(&inbox::inbox(&inbox::Input {
        ws,
        now_ms,
        trimmed,
        events,
    }))
}

/// The programs of the checks still queued or running.
fn waited(checks: &[ob_state::CheckFacts]) -> Vec<String> {
    checks
        .iter()
        .filter(|check| check.status != "failed")
        .filter_map(|check| check.group.clone())
        .collect()
}

fn feedback_counts(meta: &Path, names: &[String]) -> BTreeMap<String, FeedbackCounts> {
    names
        .iter()
        .filter_map(|ws| {
            let records = ob_findings::feedback::records(meta, ws);

            feedback::counts(&records).map(|counts| (ws.clone(), counts))
        })
        .collect()
}

fn sidebar_view(
    meta: &Path,
    probe: Probe<'_>,
    draw: &Draw<'_>,
    settings: &Settings,
) -> Result<Value, ViewError> {
    let raw = state(meta)?;
    let read = typed(&raw)?;
    // the step lists read it too: hand them this parse, not a second one
    drop(draw.state.set(raw));
    let names: Vec<String> = read
        .workspaces
        .iter()
        .map(|(ws, _)| ws.to_owned())
        .collect();
    let agents: BTreeMap<String, AgentIn> = names
        .iter()
        .filter_map(|ws| agent_detail(meta, ws, probe).map(|agent| (ws.clone(), agent)))
        .collect();
    let turns = names
        .iter()
        .filter_map(|ws| turn_summary(meta, ws).map(|turn| (ws.clone(), turn)))
        .collect();

    let inbox = names
        .iter()
        .map(|ws| (ws.clone(), ob_fs::inbox::unread_count(meta, ws)))
        .filter(|(_, unread)| *unread > 0)
        .collect();
    let stuck = names
        .iter()
        .map(|ws| (ws.clone(), ob_fs::inbox::stuck_count(meta, ws)))
        .filter(|(_, stuck)| *stuck > 0)
        .collect();

    let waiting = waiting_requests(meta, probe.now_ms);
    let mut marks = settings.marks.clone();
    let mut holds = settings.holds.clone();
    let armadas = stored_armadas(meta);
    holds.armadas = armadas::stalls(&armadas);
    let cards = names
        .iter()
        .map(|ws| {
            let asked = waiting.get(ws).copied().unwrap_or(0);
            let seen = facts::gather(
                meta,
                ws,
                agents.get(ws),
                &read,
                facts::Live {
                    requests: asked,
                    alive: probe.alive,
                    held: draw.held(ws),
                },
            );

            if !seen.checks.is_empty() {
                marks.entry(ws.clone()).or_default().checks = true;
                holds.checks.insert(ws.clone(), waited(&seen.checks));
            }

            Ok((ws.clone(), card_of(draw, ws, agents.get(ws), &seen)?))
        })
        .collect::<Result<_, ViewError>>()?;

    let tops = names
        .iter()
        .filter_map(|ws| draw.held(ws).and_then(top_in).map(|top| (ws.clone(), top)))
        .collect();
    let contexts = names
        .iter()
        .filter_map(|ws| context_of(meta, ws, probe.now_ms).map(|read| (ws.clone(), read)))
        .collect();

    model(&sidebar::sidebar(&sidebar::Input {
        tops,
        contexts,
        state: read,
        agents,
        turns,
        checks: draw.prs().to_vec(),
        inbox,
        stuck,
        feedback: feedback_counts(meta, &names),
        marks,
        holds,
        armadas,
        cards,
        limits: fs::read_to_string(meta.join("limits.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok()),
        working_hours: settings.working_hours.clone(),
        offset_min: settings.offset_min,
        mains: mains_in(meta),
        now: probe.now_ms,
        // obd or the `ob view` CLI; all crates share the workspace version.
        version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        records: settings
            .decorators
            .iter()
            .filter_map(|SidebarDecorator { id, .. }| {
                let file = meta.join("decorators").join(format!("{id}.json"));
                let record = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;

                Some((id.clone(), record))
            })
            .collect(),
        decorators: settings.decorators.clone(),
        groups: settings.groups.clone(),
    }))
}

/// Serves `GET /view/<path>`.
///
/// # Errors
///
/// `NoView` for an unknown view, bad name or unwanted argument; `NoWorkspace` when not in `state.json`;
/// `State` for an unparsable `state.json` or unreadable record.
pub fn view(meta: &Path, path: &str, probe: Probe<'_>, bots: Bots) -> Result<Value, ViewError> {
    view_with(meta, path, (probe, bots), &Settings::default(), &|_| {
        worklist::Facts::default()
    })
}

#[derive(Debug, Default)]
pub struct Settings {
    /// The tool names that class a check whose ticket carries no kind; unset, it draws as other.
    pub vocabulary: Option<Vocabulary>,
    pub look: Registry,
    /// What the root config renames or recolours of the sidebar's groups.
    pub groups: Vec<GroupLook>,
    /// The root config's extra words for each kind of work.
    pub kinds: Vec<KindWords>,
    pub decorators: Vec<SidebarDecorator>,
    pub review_env: Option<bool>,
    pub worklist: Option<Arc<Value>>,
    pub lists: ob_prlist::Lists,
    pub tops: Tops,
    /// What obd read of each workspace for the sidebar.
    pub marks: BTreeMap<String, sidebar::Marks>,
    /// What obd read of the pressure loop for the sidebar.
    pub holds: Holds,
    /// The root config's parsed `working-hours`.
    pub working_hours: Option<Value>,
    /// Minutes the local zone is east of UTC; the caller reads it.
    pub offset_min: f64,
    /// The automation log's limits, which the caller reads from the root.
    pub automation: ob_automation::AutomationSection,
    /// Claude Code's `projects` folder, which the caller finds.
    pub claude_projects: Option<PathBuf>,
}

pub type Tops = BTreeMap<String, Arc<Value>>;

impl Settings {
    /// `root` is the parsed `config.yml`, null without one.
    #[must_use]
    pub fn of(root: &Value, vocabulary: Vocabulary) -> Self {
        Self {
            vocabulary: Some(vocabulary),
            look: look(root),
            groups: group_looks(root),
            kinds: StateSection::load(root).map_or_default(|section| section.kinds),
            decorators: decorators(root),
            review_env: Some(root.pointer("/review-env/enabled") == Some(&Value::Bool(true))),
            worklist: None,
            lists: ob_prlist::Lists::default(),
            tops: Tops::default(),
            marks: BTreeMap::new(),
            holds: Holds::default(),
            working_hours: working_hours(root, vocabulary),
            offset_min: 0.0,
            automation: ob_automation::AutomationSection::default(),
            claude_projects: None,
        }
    }
}

/// None without any, or when the root config is invalid (`config show` says why).
fn working_hours(root: &Value, vocabulary: Vocabulary) -> Option<Value> {
    let layers = ob_config::root_layers_from(
        Some(root).filter(|root| !root.is_null()),
        "config.yml",
        vocabulary,
    );

    layers.ok()?.to_json().get("workingHours").cloned()
}

/// A bad `state:` section draws the compiled-in rows: `config show` reports it, and a card must still draw.
fn look(root: &Value) -> Registry {
    StateSection::registry(root).unwrap_or_default()
}

/// Empty for a bad section, as its cards draw the compiled-in rows.
fn group_looks(root: &Value) -> Vec<GroupLook> {
    let rows = StateSection::registry(root)
        .and_then(|_| StateSection::load(root))
        .map_or_default(|section| section.rows);

    Group::ALL
        .into_iter()
        .filter_map(|group| {
            let (label, color) = group.restyled(&rows)?;

            Some(GroupLook {
                key: group.key().to_owned(),
                label,
                color,
            })
        })
        .collect()
}

/// An id that is not a plain file name is left out, since it names a record file.
fn decorators(root: &Value) -> Vec<SidebarDecorator> {
    let plain = |id: &str| {
        id.starts_with(|first: char| first.is_ascii_alphanumeric())
            && id
                .chars()
                .all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '-' | '_'))
    };
    let names = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    };

    root["decorators"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry
                .get("lists")
                .is_none_or(|lists| names(lists).iter().any(|list| list == "workspaces"))
        })
        .filter_map(|entry| {
            let id = entry["id"].as_str().filter(|id| plain(id))?;

            Some(SidebarDecorator {
                id: id.to_owned(),
                groups: names(&entry["groups"]),
            })
        })
        .collect()
}

/// The claimed PRs, as `(owner/name in lower case, number)`, whose workspace is not idle.
///
/// # Errors
///
/// `State` for a damaged `state.json`.
pub fn busy_prs(
    meta: &Path,
    probe: Probe<'_>,
    tops: &Tops,
) -> Result<BTreeSet<(String, u64)>, ViewError> {
    let read = state_in(meta)?;
    let waiting = waiting_requests(meta, probe.now_ms);
    // a claim names a repo as registered, the PR list as `owner/name`
    let registry = meta.parent().map_or_default(ob_config::registry);
    let slug_of = |name: &str| {
        registry
            .iter()
            .find(|(registered, _)| registered.as_str() == name)
            .map_or_else(|| name.to_owned(), |(_, slug)| slug.clone())
            .to_lowercase()
    };
    let busy = |ws: &str| {
        let agent = agent_detail(meta, ws, probe);
        let seen = facts::gather(
            meta,
            ws,
            agent.as_ref(),
            &read,
            facts::Live {
                requests: waiting.get(ws).copied().unwrap_or(0),
                alive: probe.alive,
                held: tops.get(ws).map(Arc::as_ref),
            },
        );
        let state = ob_state::derive(&seen, probe.now_ms).state;

        !ob_state::at_rest(&state) || !state.pending.is_empty()
    };

    Ok(read
        .workspaces
        .iter()
        .filter(|(_, workspace)| {
            workspace
                .repos
                .iter()
                .any(|(_, claim)| claim.pr.is_some() || claim.branch.is_some())
        })
        .filter(|(ws, _)| busy(ws))
        .flat_map(|(_, workspace)| workspace.repos.iter())
        .flat_map(|(repo, claim)| {
            // a claim covers the whole stack its PR sits in
            let stacks = meta
                .parent()
                .and_then(|root| ob_stacks::display_stacks(root, repo).ok())
                .unwrap_or_default();
            let slug = slug_of(repo);

            ob_stacks::cover(&stacks, &[claim.branch.as_deref()], &[claim.pr])
                .prs
                .into_iter()
                .map(move |pr| (slug.clone(), pr))
        })
        .collect())
}

fn prs_view(
    meta: &Path,
    kind: &str,
    probe: Probe<'_>,
    settings: &Settings,
) -> Result<Value, ViewError> {
    let mut input = caches::prs(meta, kind, settings.lists.get(kind))?;

    if kind == "prs" {
        let busy = busy_prs(meta, probe, &settings.tops)?;

        input.rows.iter_mut().for_each(|found| {
            let key = (found.row.repo.to_lowercase(), found.row.number);
            found.row.busy = busy.contains(&key).then_some(true);
        });
    }

    input.review_env = settings.review_env;
    model(&prs::prs(input))
}

fn seen_of(
    draw: &Draw<'_>,
    ws: &str,
    agent: Option<&AgentIn>,
    probe: Probe<'_>,
) -> Result<ob_state::Facts, ViewError> {
    let read = state_in(draw.meta)?;
    let asked = waiting_requests(draw.meta, probe.now_ms)
        .get(ws)
        .copied()
        .unwrap_or(0);

    Ok(facts::gather(
        draw.meta,
        ws,
        agent,
        &read,
        facts::Live {
            requests: asked,
            alive: probe.alive,
            held: draw.held(ws),
        },
    ))
}

fn agent_view(
    meta: &Path,
    ws: String,
    probe: Probe<'_>,
    draw: &Draw<'_>,
) -> Result<Value, ViewError> {
    let context = (ws == ORCHESTRATOR)
        .then(|| context_of(meta, &ws, probe.now_ms))
        .flatten()
        .map(|read| ContextUse {
            pct: read.pct,
            compacted: read.compacted,
        });
    let agent = agent_detail(meta, &ws, probe);
    let seen = seen_of(draw, &ws, agent.as_ref(), probe)?;

    let drawn = card_of(draw, &ws, agent.as_ref(), &seen)?;

    model(&sidebar::agent(AgentInput {
        context,
        settings: None,
        browser: browser_card(meta, &ws, probe.alive),
        agent,
        turn: turn_summary(meta, &ws),
        state: Some(drawn),
        ws,
    }))
}

/// [`view`] with the card rows and decorators of `settings`.
///
/// # Errors
///
/// As [`view`].
pub fn view_with(
    meta: &Path,
    path: &str,
    (probe, bots): (Probe<'_>, Bots),
    settings: &Settings,
    facts: worklist::FactsOf<'_>,
) -> Result<Value, ViewError> {
    let mut parts = path.split('/');
    let (name, arg, extra) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
    let no_view = || ViewError::NoView(path.to_owned());
    let draw = Draw {
        vocabulary: settings.vocabulary,
        bots,
        look: &settings.look,
        meta,
        now: probe.now_ms,
        tops: &settings.tops,
        work: settings.worklist.as_deref(),
        kinds: &settings.kinds,
        state: OnceCell::new(),
        pr_list: settings.lists.get("prs"),
        prs: OnceCell::new(),
    };

    if extra.is_some() {
        return Err(no_view());
    }

    let for_ws = || -> Result<String, ViewError> {
        let ws = arg.filter(|ws| is_name(ws)).ok_or_else(no_view)?;
        let read = state_in(meta)?;
        let known = read.workspaces.iter().any(|(name, _)| name == ws);

        if known {
            Ok(ws.to_owned())
        } else {
            Err(ViewError::NoWorkspace(ws.to_owned()))
        }
    };

    match (name, arg) {
        ("sidebar", None) => sidebar_view(meta, probe, &draw, settings),
        ("agent", _) => {
            let ws = if arg == Some(ORCHESTRATOR) {
                ORCHESTRATOR.to_owned()
            } else {
                for_ws()?
            };

            agent_view(meta, ws, probe, &draw)
        }
        ("turns", _) => turns_view(meta, for_ws()?, probe.now_ms),
        ("tasks", _) => tasks_view(meta, for_ws()?),
        ("inbox", _) => inbox_view(meta, for_ws()?, probe.now_ms),
        ("feedback", _) => feedback_view(meta, for_ws()?),
        ("held", _) => held_view(meta, for_ws()?, settings.lists.get("reviews")),
        ("requests", None) => requests_view(meta, probe.now_ms),
        ("milestones", None) => model(&crate::milestones::milestones(
            json_file(&meta.join(crate::milestones::FILE))
                .and_then(|raw| serde_json::from_value(raw).ok())
                .unwrap_or_default(),
        )),
        ("releases", None) => releases_view(meta),
        ("departures", None) => departures_view(meta),
        ("labels", None) => labels_view(meta, &settings.tops),
        ("work-index", None) => work_index_view(meta, settings, probe.now_ms),
        ("automation", arg) => {
            let query =
                automation::query(arg.unwrap_or_default(), probe.now_ms).ok_or_else(no_view)?;

            automation_view(meta, settings.automation, &query)
        }
        ("finished", None) => finished_list(meta, probe.now_ms),
        ("finished", Some(ws)) => finished_summary(meta, ws, settings, probe.now_ms),
        ("find", Some(query)) => find_view(meta, query, probe.now_ms),
        ("armadas", None) => model(&armadas::armadas(armadas_view(meta))),
        ("armadas", Some(name)) => armada_summary_view(meta, name, &draw, probe),
        ("repos", None) => model(&repos::repos(repos_view(meta, probe.now_ms)?)),
        ("proposals", None) => proposals_view(meta),
        ("top", _) => {
            let ws = for_ws()?;

            let agent = agent_detail(meta, &ws, probe);
            let seen = seen_of(&draw, &ws, agent.as_ref(), probe)?;
            let mut input = caches::top(draw.held(&ws), &ws);

            input.state = Some(card_of(&draw, &ws, agent.as_ref(), &seen)?);
            model(&top::top(input))
        }
        ("worklist", None) => {
            let mut input = caches::worklist(settings.worklist.as_deref());

            input.facts = facts(&input.cache.rows);
            model(&worklist::worklist(input))
        }
        ("prs", Some(kind @ ("prs" | "reviews"))) => prs_view(meta, kind, probe, settings),
        _ => Err(no_view()),
    }
}
