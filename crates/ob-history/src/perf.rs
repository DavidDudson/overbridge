//! Every window of the perf views, computed and serialised as `perf.json`.

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use ob_proto::gui::TaskCounts;
use serde_json::{Map, Value, json};

use crate::deps::Deps;
use crate::error::HistoryError;
use crate::lean::LeanCheck;
use crate::num::num;
pub use crate::parts::Parts;
use crate::parts::{Loaded, WsPart};
use crate::record::{Record, WsRecords};
use crate::store::{Files, Logs};
use crate::time::parse_iso;
use crate::views::Tool;
use crate::{calls, pressure, prs, reclaims, repos, reviews, series, stages, store, summary};

/// Each workspace's part, in name order.
type Workspaces = [(String, Arc<WsPart>)];

/// The windows the perf tab cycles through: label and length in ms, none for all time.
pub const WINDOWS: [(&str, Option<f64>); 4] = [
    ("1h", Some(3_600_000.0)),
    ("24h", Some(86_400_000.0)),
    ("7d", Some(604_800_000.0)),
    ("all", None),
];

const DAY_MS: f64 = 86_400_000.0;

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_owned(), value);
}

/// Task counts per workspace: every live one as the state has it now, then each removed one whose last record falls in the
/// window.
fn tasks(all: &Workspaces, deps: &Deps, since: f64) -> Vec<Value> {
    let live = deps
        .tasks
        .iter()
        .filter_map(|(ws, counts)| Some(task_row(ws, (*counts)?, false)));
    let removed = all.iter().filter_map(|(name, part)| {
        if deps
            .tasks
            .iter()
            .any(|(ws, _)| store::safe_name(ws) == *name)
        {
            return None;
        }
        let (at, counts) = part.tasks?;

        (at >= since).then(|| task_row(name, counts, true))
    });

    live.chain(removed).collect()
}

fn task_row(ws: &str, counts: TaskCounts, removed: bool) -> Value {
    json!({
        "ws": ws,
        "left": counts.left,
        "blocked": counts.blocked,
        "acsMet": counts.acs_met,
        "acsSkipped": counts.acs_skipped,
        "acsOpen": counts.acs_open,
        "removed": removed,
    })
}

/// Claimed workspaces with no turn in `idle_days` days, the idlest first.
fn idle(all: &Workspaces, deps: &Deps, now: f64) -> Value {
    let last = |ws: &str| {
        all.iter()
            .find(|(name, _)| name == ws)
            .and_then(|(_, part)| part.last_turn)
    };

    idle_rows(&deps.claims, &last, deps.idle_days, now)
}

/// The idle workspaces among `claims`, whose last turn `last` looks up.
#[must_use]
pub fn idle_rows(
    claims: &[crate::deps::Claim],
    last: &dyn Fn(&str) -> Option<f64>,
    idle_days: f64,
    now: f64,
) -> Value {
    let mut rows: Vec<(String, f64, Option<f64>)> = Vec::new();
    for claim in claims.iter().filter(|ch| !ch.paused) {
        let last = last(&claim.ws);
        let created = claim.created.as_deref().and_then(parse_iso);
        let Some(since) = last.or(created) else {
            continue;
        };
        if now - since < idle_days * DAY_MS {
            continue;
        }
        rows.push((claim.ws.clone(), ((now - since) / DAY_MS).floor(), last));
    }
    rows.sort_by(|first, second| {
        second
            .1
            .total_cmp(&first.1)
            .then_with(|| first.0.cmp(&second.0))
    });
    Value::Array(
        rows.into_iter()
            .map(|(ws, days, last)| {
                let mut row = Map::new();
                put(&mut row, "ws", Value::String(ws));
                put(&mut row, "idleDays", num(days));
                if let Some(at) = last {
                    put(&mut row, "lastTurnAt", num(at));
                }
                Value::Object(row)
            })
            .collect(),
    )
}

/// A window's bounds: the time of the read, where the window starts and whether it holds all of history.
#[derive(Clone, Copy)]
struct Bounds {
    now: f64,
    since: f64,
    all_time: bool,
}

/// Each workspace's records in the window; for all time, only those the parts do not already fold.
fn records_within(all: &Workspaces, bounds: Bounds) -> Vec<WsRecords<'_>> {
    all.iter()
        .map(|(ws, part)| WsRecords {
            ws,
            records: if bounds.all_time {
                Vec::new()
            } else {
                part.recent
                    .iter()
                    .filter(|rec| rec.at() >= bounds.since)
                    .collect()
            },
        })
        .collect()
}

fn call_rows(all: &Workspaces, within: &[WsRecords<'_>], bounds: Bounds) -> Vec<Value> {
    if bounds.all_time {
        return calls::held_rows(
            all.iter()
                .map(|(ws, part)| (ws.as_str(), part.calls.at(bounds.now))),
        );
    }
    let recent = calls::recent(
        within
            .iter()
            .map(|weight| (weight.ws, weight.records.iter().copied())),
        Tool::All,
        bounds.now,
    );
    calls::perf_rows(&recent)
}

fn pr_rows(all: &Workspaces, within: &[WsRecords<'_>], deps: &Deps, bounds: Bounds) -> Value {
    Value::Array(
        all.iter()
            .zip(within)
            .filter_map(|((ws, part), weight)| {
                let links = deps.links.get(ws)?;
                let facts = if bounds.all_time {
                    Cow::Borrowed(&part.prs)
                } else {
                    Cow::Owned(prs::facts(&weight.records, deps.prices.as_ref()))
                };
                Some(prs::rows_since(ws, &facts, links, bounds.since))
            })
            .flatten()
            .collect(),
    )
}

/// The repo view; all of history from what the parts keep.
fn repo_view(all: &Workspaces, within: &[WsRecords<'_>], bounds: Bounds) -> Value {
    if bounds.all_time {
        let runs = all
            .iter()
            .flat_map(|(_, part)| part.lean.checks.iter().map(LeanCheck::run));
        return repos::summarize_runs(runs.collect());
    }
    let every: Vec<&Record> = within
        .iter()
        .flat_map(|weight| weight.records.iter().copied())
        .collect();
    repos::summarize(&every)
}

fn pressure_view(all: &Workspaces, within: &[WsRecords<'_>], deps: &Deps, bounds: Bounds) -> Value {
    if bounds.all_time {
        let spans: Vec<pressure::Span<'_>> = all
            .iter()
            .flat_map(|(_, part)| part.lean.checks.iter().map(LeanCheck::span))
            .collect();
        return pressure::of_spans(&spans, deps.max_parallel, deps.utc_offset_minutes);
    }
    pressure::compute(within, deps.max_parallel, deps.utc_offset_minutes)
}

fn reclaim_view(all: &Workspaces, within: &[WsRecords<'_>], bounds: Bounds) -> Value {
    if bounds.all_time {
        return reclaims::reclaim_rows(
            all.iter()
                .map(|(ws, part)| (ws.as_str(), part.lean.reclaims.iter().collect())),
        );
    }
    reclaims::reclaims(within)
}

fn denial_view(all: &Workspaces, within: &[WsRecords<'_>], bounds: Bounds) -> Value {
    if bounds.all_time {
        return reclaims::denial_rows(all.iter().flat_map(|(ws, part)| {
            part.lean
                .denials
                .iter()
                .map(move |denial| (ws.as_str(), denial))
        }));
    }
    reclaims::denials(within)
}

/// The usage, machine and limits views of the window.
fn put_series(view: &mut Map<String, Value>, series: &series::Series, deps: &Deps, bounds: Bounds) {
    let Bounds { now, since, .. } = bounds;
    put(
        view,
        "usage",
        series::usage_rows(series, since, now, deps.usage_gap_ms),
    );
    if let Some(machine) = series::machine_view(series, since, now, deps.usage_gap_ms) {
        put(view, "machine", machine);
    }
    put(
        view,
        "limits",
        series::limits_view_at(
            series,
            (since, now),
            deps.usage_gap_ms,
            deps.working_hours.as_ref(),
            deps.utc_offset_minutes,
        ),
    );
}

/// One window's views.
fn window(loaded: &Loaded, deps: &Deps, bounds: Bounds) -> Value {
    let Bounds {
        now,
        since,
        all_time,
    } = bounds;
    let prices = deps.prices.as_ref();
    let all = loaded.history.as_slice();
    let within = records_within(all, bounds);

    let summaries: Vec<Cow<'_, summary::Summary>> = all
        .iter()
        .zip(&within)
        .map(|((_, part), weight)| {
            if all_time {
                Cow::Borrowed(&part.summary)
            } else {
                Cow::Owned(summary::fold(&weight.records, prices))
            }
        })
        .collect();
    let tallies: Vec<Vec<stages::StageTally>> = all
        .iter()
        .map(|(_, part)| part.timeline.tallies(now, since))
        .collect();
    let workspaces: Vec<Value> = within
        .iter()
        .zip(&summaries)
        .zip(&tallies)
        .map(|((weight, text), item)| {
            let mut row = Map::new();
            put(&mut row, "ws", Value::String(weight.ws.to_owned()));
            put(&mut row, "summary", text.to_json());
            put(&mut row, "stages", stages::to_json(item));
            Value::Object(row)
        })
        .collect();
    let dashboard = summary::merge(&summaries.iter().map(Cow::as_ref).collect::<Vec<_>>());
    let dashboard_json = dashboard.to_json();
    let mut view = Map::new();
    put(&mut view, "workspaces", Value::Array(workspaces));
    put(&mut view, "repos", repo_view(all, &within, bounds));
    put(&mut view, "dashboard", dashboard_json.clone());
    put(&mut view, "commands", repos::command_rows(&dashboard_json));
    put(
        &mut view,
        "calls",
        Value::Array(call_rows(all, &within, bounds)),
    );
    put(&mut view, "prs", pr_rows(all, &within, deps, bounds));
    put(
        &mut view,
        "cycles",
        prs::cycles(all.iter().filter_map(|(ws, _)| deps.links.get(ws)), since),
    );
    put(
        &mut view,
        "pressure",
        pressure_view(all, &within, deps, bounds),
    );
    put(
        &mut view,
        "stages",
        stages::to_json(&stages::merged(&tallies)),
    );
    put(&mut view, "reclaims", reclaim_view(all, &within, bounds));
    put(&mut view, "denials", denial_view(all, &within, bounds));
    put(
        &mut view,
        "errors",
        reclaims::errors(&loaded.errors.0, since),
    );
    put(
        &mut view,
        "reviews",
        reviews::latest(
            all.iter()
                .map(|(ws, part)| (ws.as_str(), part.panels.as_slice())),
            since,
        ),
    );
    put_series(&mut view, &loaded.series, deps, bounds);
    let task_rows = tasks(all, deps, since);
    if !task_rows.is_empty() {
        put(&mut view, "tasks", Value::Array(task_rows));
    }
    Value::Object(view)
}

/// Every workspace's records, each file read on a thread of its own pool.
pub(crate) fn read_all(
    logs: &dyn Logs,
    dir: &str,
    since: f64,
) -> Result<Vec<(String, Vec<Record>)>, HistoryError> {
    let names = logs.workspaces(dir);
    let parts = in_parts(&names, |part| {
        part.iter()
            .map(|ws| (ws.clone(), store::records_since(logs, dir, ws, since)))
            .collect::<Vec<_>>()
    })?;

    Ok(parts.into_iter().flatten().collect())
}

/// `read` over contiguous parts of `names`, one thread each, answered in the order of the names.
pub(crate) fn in_parts<T: Send>(
    names: &[String],
    read: impl Fn(&[String]) -> T + Sync,
) -> Result<Vec<T>, HistoryError> {
    let width = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let chunk = names.len().div_ceil(width).max(1);
    let reader = &read;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for part in names.chunks(chunk) {
            handles.push(scope.spawn(move || reader(part)));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().ok().ok_or(HistoryError::ReaderPanicked))
            .collect()
    })
}

/// Every window over the history under `meta`, at `now`.
///
/// # Errors
/// A reader or window thread panicked.
pub fn compute(meta: &Path, deps: &Deps, now: f64) -> Result<Value, HistoryError> {
    compute_from(&Files(meta), deps, now)
}

/// # Errors
/// A reader or window thread panicked.
pub fn compute_from(logs: &dyn Logs, deps: &Deps, now: f64) -> Result<Value, HistoryError> {
    compute_held(logs, &Parts::default(), deps, now)
}

/// [`compute_from`], reading only what changed since `parts` was last used.
///
/// # Errors
/// A reader or window thread panicked.
pub fn compute_held(
    logs: &dyn Logs,
    parts: &Parts,
    deps: &Deps,
    now: f64,
) -> Result<Value, HistoryError> {
    let loaded = parts.load(logs, deps.prices.as_ref(), now)?;

    let views: Vec<Value> = std::thread::scope(|scope| {
        let held = &loaded;
        let mut handles = Vec::new();
        for (_, ms) in WINDOWS {
            let bounds = Bounds {
                now,
                since: ms.map_or(0.0, |ms| now - ms),
                all_time: ms.is_none(),
            };
            handles.push(scope.spawn(move || window(held, deps, bounds)));
        }
        handles
            .into_iter()
            .map(|hours| hours.join().ok().ok_or(HistoryError::WindowPanicked))
            .collect::<Result<Vec<_>, HistoryError>>()
    })?;
    let mut windows = Map::new();
    for ((label, _), view) in WINDOWS.iter().zip(views) {
        put(&mut windows, label, view);
    }
    let mut out = Map::new();
    put(&mut out, "at", num(now));
    put(&mut out, "windows", Value::Object(windows));
    put(&mut out, "idle", idle(&loaded.history, deps, now));
    put(&mut out, "idleDays", num(deps.idle_days));
    Ok(Value::Object(out))
}
