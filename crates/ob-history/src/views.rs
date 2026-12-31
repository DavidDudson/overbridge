//! `overbridge history`: which view an argument list asks for, and the text or JSON it prints.
//!
//! The views fold the history files in `<meta>/history`. A view this module does not fold is [`Ran::NotPorted`].

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::call_text::call_lines as view_lines;
use crate::call_views::{call_rows, call_view_json, is_call_view};
use crate::calls::{self, call_lines};
use crate::ci_prices::RunnerRates;
use crate::deps::Deps;
use crate::error::{HistoryError, PlanError};
use crate::filter::{self, Criteria, parse_duration, parse_size};
use crate::num::num;
use crate::prices::Prices;
use crate::record::Linked;
use crate::record::{Record, WsRecords};
use crate::report::{
    command_line, denial_table_lines, field, merge_denials, repo_lines, summary_lines, text,
};
use crate::store::{Files, Logs};
use crate::{
    asks, blocked, cache, ci_cost, context_view, cost_total, faults, flaky, jobs, pr_view, queue,
    recommended, review_report, spend, usage_view, work_type,
};
use crate::{
    capacity, loops, perf, pressure, prs, reclaims, repos, reviews, series, stages, store, summary,
};

pub use crate::error::USAGE;

/// Every accepted `--by`.
const VIEWS: [&str; 35] = [
    "repo",
    "commands",
    "total",
    "type",
    "prs",
    "skills",
    "queue",
    "usage",
    "machine",
    "denials",
    "errors",
    "reviews",
    "calls",
    "cache",
    "blocked",
    "hooks",
    "lsp",
    "jobs",
    "gh",
    "context",
    "patterns",
    "output",
    "retries",
    "repl",
    "chains",
    "failures",
    "scripts",
    "gates",
    "asks",
    "recommended",
    "capacity",
    "flaky",
    "ci",
    "cost",
    "",
];

/// The views folded here (`hooks` and `lsp` have their own modules).
const PORTED: [&str; 26] = [
    "repo",
    "commands",
    "total",
    "type",
    "hooks",
    "lsp",
    "calls",
    "cache",
    "blocked",
    "context",
    "jobs",
    "queue",
    "denials",
    "errors",
    "skills",
    "prs",
    "reviews",
    "usage",
    "machine",
    "asks",
    "recommended",
    "gh",
    "capacity",
    "flaky",
    "ci",
    "cost",
];

/// The usage gap when no deps file says otherwise.
const DEFAULT_USAGE_GAP_MS: f64 = 150_000.0;

/// Whether this crate answers `view` (`--by`, none for the per-workspace summary): it folds the view, or rejects it as unknown.
/// A known view it does not fold is not answered.
#[must_use]
pub fn ported(view: Option<&str>) -> bool {
    view.is_none_or(|val| PORTED.contains(&val) || is_call_view(Some(val)) || !VIEWS.contains(&val))
}

/// The arguments of `overbridge history`, as given.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub by: Option<String>,
    pub ws: Option<String>,
    pub hours: Option<f64>,
    pub json: bool,
    pub idle: bool,
    pub tool: Option<String>,
    pub slower_than: Option<String>,
    pub larger_than: Option<String>,
    /// With `--by ci`: `ws`, `workflow`, `job` or `check`.
    pub group: Option<String>,
    pub workflow: Option<String>,
    pub job: Option<String>,
    /// With `--by cost`: only this armada's workspaces.
    pub armada: Option<String>,
    pub flags: Flags,
}

/// The filters that take no value.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    pub failed: bool,
    pub retried: bool,
}

/// Which tool's calls `--by calls` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Bash,
    Repl,
    Poll,
    All,
}

/// What `--by`, `--tool` and the filters mean once checked.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    pub(crate) criteria: Criteria,
    pub(crate) tool: Tool,
    pub(crate) group: ci_cost::Group,
}

/// Checks `o`.
///
/// # Errors
/// The usage line, with a note when a duration or size did not parse or a filter has no view to apply to.
pub fn plan(opts: &Options) -> Result<Plan, PlanError> {
    if opts.hours.is_some_and(|head| head.is_nan() || head <= 0.0) {
        return Err(PlanError::Usage);
    }
    if opts
        .by
        .as_deref()
        .is_some_and(|second| !VIEWS.contains(&second))
    {
        return Err(PlanError::Usage);
    }
    let slower = opts.slower_than.as_deref().map(parse_duration);
    let larger = opts.larger_than.as_deref().map(parse_size);
    let filtering = opts.slower_than.is_some()
        || opts.larger_than.is_some()
        || opts.flags.failed
        || opts.flags.retried;
    if slower == Some(None) || larger == Some(None) {
        return Err(PlanError::BadMeasure);
    }
    let tool = match opts.tool.as_deref().map(str::to_lowercase).as_deref() {
        None | Some("all") => Tool::All,
        Some("bash") => Tool::Bash,
        Some("repl") => Tool::Repl,
        Some("poll") => Tool::Poll,
        Some(_) => return Err(PlanError::Usage),
    };
    let ci_only = opts.group.is_some() || opts.workflow.is_some() || opts.job.is_some();
    if ci_only && opts.by.as_deref() != Some("ci") {
        return Err(PlanError::CiFlagWithoutCi);
    }
    if opts.armada.is_some() && opts.by.as_deref() != Some("cost") {
        return Err(PlanError::ArmadaWithoutCost);
    }
    let group = opts
        .group
        .as_deref()
        .map_or_else(|| Some(ci_cost::Group::default()), ci_cost::Group::parse)
        .ok_or(PlanError::Usage)?;
    let commands_filters = opts.by.as_deref() == Some("commands")
        && opts.tool.is_none()
        && !opts.flags.retried
        && larger.is_none();
    if (filtering || opts.tool.is_some())
        && opts.by.as_deref() != Some("calls")
        && !commands_filters
    {
        return Err(PlanError::FilterWithoutCalls);
    }
    Ok(Plan {
        criteria: Criteria {
            outcome: None,
            slower_than_ms: slower.flatten(),
            failed: opts.flags.failed,
            retried: opts.flags.retried,
            larger_than_chars: larger.flatten(),
        },
        tool,
        group,
    })
}

/// What a view printed: stdout and stderr, each already ending in a newline.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Printed {
    pub out: String,
    pub err: String,
}

/// The result of asking for a view.
#[derive(Debug, PartialEq, Eq)]
pub enum Ran {
    Printed(Printed),
    /// The view is not folded by this crate.
    NotPorted,
}

/// What a view reads besides the history files.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub meta: &'a Path,
    pub logs: &'a dyn Logs,
    pub now: f64,
    pub prices: Option<&'a Prices>,
    /// The check queue's `max-parallel`, when configured.
    pub max_parallel: Option<f64>,
    /// Local time's offset from UTC in minutes, for the hour of a check run.
    pub utc_offset_minutes: f64,
    /// The deps file, for the links, the usage gap and the working hours.
    pub deps: Option<&'a Deps>,
}

fn pretty(val: &Value) -> String {
    serde_json::to_string_pretty(val).unwrap_or_default()
}

fn array(val: Value) -> Vec<Value> {
    if let Value::Array(first) = val {
        first
    } else {
        Vec::new()
    }
}

/// One workspace's records, or every workspace's, for the window from `since`.
fn read(
    env: &Env<'_>,
    ws: Option<&str>,
    since: f64,
) -> Result<Vec<(String, Vec<Record>)>, HistoryError> {
    ws.map_or_else(
        || perf::read_all(env.logs, "history", since),
        |ws| {
            let records = store::records_since(env.logs, "history", ws, since);
            Ok(vec![(ws.to_owned(), records)])
        },
    )
}

struct Row {
    ws: String,
    summary: summary::Summary,
    stages: Vec<Value>,
    denials: Vec<Value>,
}

fn rows(env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Vec<Row> {
    all.iter()
        .map(|(ws, records)| {
            let within: Vec<&Record> = records.iter().filter(|rec| rec.at() >= since).collect();
            let denials = array(reclaims::denials(&[WsRecords {
                ws,
                records: within.clone(),
            }]));
            Row {
                ws: ws.clone(),
                summary: summary::fold(&within, env.prices),
                stages: array(stages::to_json(&stages::per_workspace(
                    records,
                    env.now,
                    since,
                    env.prices,
                    env.deps.is_none_or(|deps| deps.lists(ws)),
                ))),
                denials,
            }
        })
        .collect()
}

fn row_json(rec: &Row) -> Value {
    let mut model = Map::new();
    model.insert("ws".to_owned(), Value::String(rec.ws.clone()));
    model.insert("summary".to_owned(), rec.summary.to_json());
    model.insert("stages".to_owned(), Value::Array(rec.stages.clone()));
    model.insert("denials".to_owned(), Value::Array(rec.denials.clone()));
    Value::Object(model)
}

fn lines(out: &mut String, ls: &[String]) {
    out.push_str(&ls.join("\n"));
    out.push('\n');
}

/// `--by repo`: check runs per repo, busiest first.
fn by_repo(all: &[(String, Vec<Record>)], since: f64, json: bool) -> Printed {
    let every: Vec<&Record> = all
        .iter()
        .flat_map(|(_, records)| records.iter().filter(|rec| rec.at() >= since))
        .collect();
    let mut list = array(repos::summarize(&every));
    list.sort_by(|first, second| {
        field(second, "ms")
            .total_cmp(&field(first, "ms"))
            .then_with(|| repos::locale_compare(text(first, "repo"), text(second, "repo")))
    });
    let mut point = Printed::default();
    if json {
        point.out = format!("{}\n", pretty(&Value::Array(list)));
    } else if list.is_empty() {
        point.err.push_str("no check runs yet\n");
    } else {
        for rec in &list {
            lines(&mut point.out, &repo_lines(rec));
        }
    }
    point
}

/// `--by calls` and the call views: they fold the records of the window only.
fn by_calls(
    opts: &Options,
    point: &Plan,
    env: &Env<'_>,
    mut all: Vec<(String, Vec<Record>)>,
    since: f64,
) -> Printed {
    for (_, records) in &mut all {
        records.retain(|rec| rec.at() >= since);
    }
    let mut out = Printed::default();
    if opts.by.as_deref() == Some("calls") {
        let read = calls::recent(
            all.iter().map(|(ws, records)| (ws.as_str(), records)),
            point.tool,
            env.now,
        );
        let kept = calls::filtered(&read, &point.criteria);
        if opts.json {
            out.out = format!(
                "{}\n",
                pretty(&Value::Array(
                    kept.iter().map(calls::Call::to_json).collect()
                ))
            );
        } else {
            lines(
                &mut out.out,
                &call_lines(read.len(), &kept, point.tool, &point.criteria, env.now),
            );
        }
        return out;
    }
    let view = opts.by.as_deref().unwrap_or_default();
    let rows: Vec<_> = all
        .iter()
        .flat_map(|(ws, records)| call_rows(ws, records))
        .collect();
    let refs: Vec<_> = rows.iter().collect();
    if opts.json {
        out.out = format!("{}\n", pretty(&call_view_json(view, &refs)));
    } else {
        lines(&mut out.out, &view_lines(view, &refs, 25));
    }
    out
}

/// `--by gh`: GitHub requests and points per caller and resource.
fn by_gh(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let rows = spend::rows(env.logs, since);
    let mut out = Printed::default();
    if opts.ws.is_some() {
        out.err
            .push_str("the GitHub spend ledger records no workspace: showing all of them\n");
    }
    if opts.json {
        out.out = format!("{}\n", pretty(&spend::to_json(&rows)));
    } else {
        lines(&mut out.out, &spend::lines(&rows));
    }
    out
}

/// `--by jobs`: per-job time from the job history the server writes.
fn by_jobs(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let names = opts
        .ws
        .clone()
        .map_or_else(|| env.logs.workspaces("job-history"), |ws| vec![ws]);
    let records: Vec<Record> = names
        .iter()
        .flat_map(|ws| store::read_records_in(env.logs, "job-history", ws, since))
        .collect();
    let runs: Vec<&crate::record::JobRun> = records
        .iter()
        .filter_map(|rec| {
            if let Record::Job(job) = rec {
                Some(job)
            } else {
                None
            }
        })
        .collect();
    let window = opts.hours.map(ob_time::span::hours_ms);
    let rows = jobs::rows(&runs, window);
    let mut out = Printed::default();
    if opts.json {
        out.out = format!("{}\n", pretty(&jobs::to_json(&rows)));
    } else {
        lines(&mut out.out, &jobs::lines(&rows));
    }
    out
}

fn runner_rates(env: &Env<'_>) -> RunnerRates {
    env.deps
        .map_or_else(Default::default, |data| data.runner_rates.clone())
}

/// The recorded CI jobs of the selection, priced and grouped.
fn ci_report(opts: &Options, env: &Env<'_>, since: f64, group: ci_cost::Group) -> ci_cost::Report {
    let rows = cost_total::ci_jobs(env.meta);
    let rates = runner_rates(env);
    let filter = ci_cost::Filter {
        ws: opts.ws.as_deref(),
        workflow: opts.workflow.as_deref(),
        job: opts.job.as_deref(),
        since,
    };
    ci_cost::report(&rows, &rates, filter, group)
}

/// `--by ci`: what the recorded CI jobs cost at list price.
fn by_ci(opts: &Options, point: &Plan, env: &Env<'_>, since: f64) -> Printed {
    let report = ci_report(opts, env, since, point.group);
    let mut out = Printed::default();
    if opts.json {
        out.out = format!("{}\n", pretty(&report.to_json()));
    } else {
        lines(&mut out.out, &report.lines());
    }
    out
}

/// `--by cost`: each workspace's CI estimate and token cost, and its CI runtime and agent time.
fn by_cost(opts: &Options, env: &Env<'_>, since: f64) -> Result<Printed, HistoryError> {
    let members = opts
        .armada
        .as_deref()
        .map(|name| cost_total::armada_workspaces(env.meta, name))
        .transpose()?;
    let names = match (opts.ws.as_deref(), members) {
        (Some(ws), members) => Some(
            std::iter::once(ws.to_owned())
                .filter(|ws| members.as_ref().is_none_or(|names| names.contains(ws)))
                .collect(),
        ),
        (None, members) => members,
    };
    let runner_rates = runner_rates(env);
    let source = cost_total::Source {
        meta: env.meta,
        logs: env.logs,
        prices: env.prices,
        runner_rates: &runner_rates,
    };
    let report = cost_total::joined(source, since, names.as_ref())?;
    let mut out = Printed::default();

    if opts.json {
        out.out = format!("{}\n", pretty(&report.to_json()));
    } else {
        lines(&mut out.out, &report.lines());
    }
    Ok(out)
}

/// `--by asks`: every question put to the user and what came back.
fn by_asks(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let found = asks::read(env.meta, env.logs, opts.ws.as_deref(), since);
    let mut out = Printed::default();
    if opts.json {
        out.out = format!("{}\n", pretty(&Value::Array(found)));
    } else if found.is_empty() {
        out.out.push_str("no asks recorded\n");
    } else {
        lines(&mut out.out, &asks::lines(&found, env.now));
    }
    out
}

/// `--by recommended`: how often the recommended option was picked.
fn by_recommended(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let report = recommended::read(env.meta, env.logs, opts.ws.as_deref(), since);
    let mut out = Printed::default();
    if opts.json {
        out.out = format!("{}\n", pretty(&recommended::to_json(&report)));
    } else if report == recommended::Report::default() {
        out.out.push_str("no answered asks\n");
    } else {
        lines(&mut out.out, &recommended::lines(&report));
    }
    out
}

/// `--by errors`: the internal errors the engine recorded, one row per fingerprint.
fn by_errors(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let records = store::read_records_in(env.logs, "engine-errors", "@engine", since);
    let mut rows = array(reclaims::errors(&records, since));
    let mut out = Printed::default();
    if opts.json {
        for row in &mut rows {
            if let Some(model) = row.as_object_mut() {
                model.remove("stack");
            }
        }
        out.out = format!("{}\n", pretty(&Value::Array(rows)));
    } else if rows.is_empty() {
        out.out.push_str("no internal errors recorded\n");
    } else {
        lines(&mut out.out, &faults::error_lines(&rows, env.now));
    }
    out
}

/// `--by skills`: what the turns that invoked each skill spent.
fn by_skills(opts: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let summaries: Vec<summary::Summary> = all
        .iter()
        .map(|(_, records)| {
            let within: Vec<&Record> = records.iter().filter(|rec| rec.at() >= since).collect();
            summary::fold(&within, env.prices)
        })
        .collect();
    let total = summary::merge(&summaries.iter().collect::<Vec<_>>());
    let skills = faults::top_skills(&total);
    let mut out = Printed::default();
    if opts.json {
        let list: Vec<Value> = skills
            .iter()
            .map(|(name, key)| {
                let mut model = Map::new();
                model.insert("name".to_owned(), Value::String((*name).to_owned()));
                model.insert("turns".to_owned(), num(key.turns));
                model.insert("tokens".to_owned(), num(key.tokens));
                model.insert("cacheTokens".to_owned(), num(key.cache_tokens));
                model.insert("output".to_owned(), num(key.output));
                model.insert("usd".to_owned(), num(key.usd));
                model.insert("priced".to_owned(), num(key.priced));
                Value::Object(model)
            })
            .collect();
        out.out = format!("{}\n", pretty(&Value::Array(list)));
    } else if skills.is_empty() {
        out.out.push_str("no skill tokens yet\n");
    } else {
        let ls: Vec<String> = skills
            .iter()
            .map(|(name, key)| faults::skill_line(name, key))
            .collect();
        lines(&mut out.out, &ls);
    }
    out
}

/// `--by prs`: what each PR cost and how long it took, then the cycle time per item.
fn by_prs(opts: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let windowed: Vec<Vec<&Record>> = all
        .iter()
        .map(|(_, records)| records.iter().filter(|rec| rec.at() >= since).collect())
        .collect();
    let linked: Vec<(Linked<'_>, loops::Loops)> = all
        .iter()
        .zip(&windowed)
        .map(|((ws, history), records)| {
            let linked = Linked {
                ws,
                records,
                links: env.deps.and_then(|data| data.links.get(ws)),
            };
            // from the whole history, so a stage left before the window is still known
            let history: Vec<&Record> = history.iter().collect();
            (linked, loops::of(&history).since(since))
        })
        .collect();
    let rows: Vec<Value> = array(prs::rows_all(&linked, env.prices))
        .into_iter()
        .filter(|point| {
            field(point, "turns") > 0.0 || field(point, "checkRuns") > 0.0 || opts.hours.is_none()
        })
        .collect();
    let cycles = array(prs::cycles(
        linked.iter().filter_map(|(line, _)| line.links),
        0.0,
    ));
    let mut out = Printed::default();
    if opts.json {
        let mut model = Map::new();
        model.insert("prs".to_owned(), Value::Array(rows));
        model.insert("cycles".to_owned(), Value::Array(cycles));
        out.out = format!("{}\n", pretty(&Value::Object(model)));
    } else {
        lines(&mut out.out, &[pr_view::text_of(&rows, &cycles)]);
    }
    out
}

/// `--by reviews`: what each mob-review reviewer found, from the review records of the window.
fn by_reviews(opts: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let panels = reviews::panels_since(all, env.prices, since);
    let days = opts.hours.map_or(30.0, |head| {
        crate::num::round_js(ob_time::span::days_between(
            0.0,
            ob_time::span::hours_ms(head),
        ))
    });
    let mut out = Printed::default();
    lines(
        &mut out.out,
        &[review_report::report(&panels, days, opts.json)],
    );
    out
}

/// What `overbridge review stats` asks of the history: the window, the filters and the output form.
#[derive(Debug, Clone, Copy)]
pub struct ReviewWindow<'a> {
    pub now: f64,
    pub days: f64,
    pub ws: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub json: bool,
}

/// The reviewer report (no findings half) over the review records of the last `days`, kept to `ws` and `repo`.
///
/// # Errors
/// A history reader thread panicked.
pub fn review_stats(
    meta: &Path,
    prices: Option<&Prices>,
    window: &ReviewWindow<'_>,
) -> Result<String, HistoryError> {
    let dir = meta.join("history");
    let all = window.ws.map_or_else(
        || perf::read_all(&Files(meta), "history", 0.0),
        |ws| Ok(vec![(ws.to_owned(), store::read_records(&dir, ws, 0.0))]),
    )?;
    let since = ob_time::span::days_before(window.now, window.days);
    let mut panels = reviews::panels_since(&all, prices, since);

    if let Some(repo) = window.repo {
        panels.retain(|(_, panel)| text(panel, "repo") == repo);
    }

    Ok(review_report::report(&panels, window.days, window.json))
}

/// `--by usage` and `--by machine`: every workspace's memory and CPU, or the whole machine, and Claude's limits.
fn by_usage(opts: &Options, env: &Env<'_>, since: f64) -> Printed {
    let series = series::read_from(env.logs, "usage-history", since);
    let gap = env
        .deps
        .map_or(DEFAULT_USAGE_GAP_MS, |data| data.usage_gap_ms);
    let hours = env.deps.and_then(|data| data.working_hours.as_ref());
    let offset = env.utc_offset_minutes;
    let limits = series::limits_view_at(&series, (since, env.now), gap, hours, offset);
    let mut out = Printed::default();
    if opts.by.as_deref() == Some("machine") {
        let view = series::machine_view(&series, since, env.now, gap);
        let has_limits = usage_view::has_limits(&limits);
        if opts.json {
            let mut model = match view {
                Some(Value::Object(model)) => model,
                _ => Map::new(),
            };
            if has_limits {
                model.insert("limits".to_owned(), limits);
            }
            let value = if model.is_empty() {
                Value::Null
            } else {
                Value::Object(model)
            };
            out.out = format!("{}\n", pretty(&value));
        } else if let Some(view) = view {
            lines(
                &mut out.out,
                &usage_view::machine_lines(&view, 40, env.now, &limits, offset),
            );
        } else if has_limits {
            let mut ls = vec![usage_view::NO_MACHINE_SAMPLES.to_owned(), String::new()];
            ls.extend(usage_view::limit_lines(&limits, 40, env.now, offset));
            lines(&mut out.out, &ls);
        } else {
            lines(&mut out.out, &[usage_view::NO_MACHINE_SAMPLES.to_owned()]);
        }
        return out;
    }
    let rows: Vec<Value> = array(series::usage_rows(&series, since, env.now, gap))
        .into_iter()
        .filter(|rec| opts.ws.as_deref().is_none_or(|ws| text(rec, "ws") == ws))
        .collect();
    if opts.json {
        out.out = format!("{}\n", pretty(&Value::Array(rows)));
    } else {
        lines(
            &mut out.out,
            &[usage_view::usage_text(&rows, &limits, opts.ws.is_none())],
        );
    }
    out
}

/// The views folded from the records alone: cache, blocked, context, queue and denials.
fn by_records(
    opts: &Options,
    env: &Env<'_>,
    mut all: Vec<(String, Vec<Record>)>,
    since: f64,
) -> Printed {
    for (_, records) in &mut all {
        records.retain(|rec| rec.at() >= since);
    }
    let mut out = Printed::default();
    match opts.by.as_deref() {
        Some("cache") => {
            let every: Vec<&Record> = all.iter().flat_map(|(_, rec)| rec.iter()).collect();
            if opts.json {
                out.out = format!("{}\n", pretty(&cache::to_json(&every)));
            } else {
                lines(&mut out.out, &cache::lines(&every, 25));
            }
        }
        Some("blocked") => {
            let calls: Vec<blocked::Blocked> = all
                .iter()
                .flat_map(|(ws, rec)| blocked::calls(ws, rec))
                .collect();
            if opts.json {
                out.out = format!("{}\n", pretty(&blocked::to_json(&calls)));
            } else {
                lines(&mut out.out, &blocked::lines(&calls));
            }
        }
        Some("context") => {
            let view = context_view::view(&all);
            if opts.json {
                out.out = format!("{}\n", pretty(&view.to_json()));
            } else {
                lines(&mut out.out, &view.lines(15));
            }
        }
        Some("queue") => {
            let within: Vec<WsRecords<'_>> = all
                .iter()
                .map(|(ws, records)| WsRecords {
                    ws,
                    records: records.iter().collect(),
                })
                .collect();
            let pressure = pressure::compute(&within, env.max_parallel, env.utc_offset_minutes);
            if opts.json {
                out.out = format!("{}\n", pretty(&pressure));
            } else if field(&pressure, "runs") > 0.0 {
                lines(&mut out.out, &queue::lines(&pressure));
            } else {
                out.out.push_str("no check runs yet\n");
            }
        }
        _ => {
            let within: Vec<WsRecords<'_>> = all
                .iter()
                .map(|(ws, records)| WsRecords {
                    ws,
                    records: records.iter().collect(),
                })
                .collect();
            let rows = array(reclaims::denials(&within));
            if opts.json {
                out.out = format!("{}\n", pretty(&Value::Array(rows)));
            } else if rows.is_empty() {
                out.out.push_str("no denied tool calls yet\n");
            } else {
                lines(&mut out.out, &denial_table_lines(&rows, env.now));
            }
        }
    }
    out
}

/// `--by flaky`: it reads the whole history, since a run is a rerun by what came before the window.
fn by_flaky(opts: &Options, env: &Env<'_>, since: f64) -> Result<Printed, HistoryError> {
    let all = read(env, opts.ws.as_deref(), 0.0)?;
    let rows = flaky::rows(&all, since);
    let mut out = Printed::default();

    if opts.json {
        out.out = format!("{}\n", pretty(&flaky::to_json(&rows)));
    } else if rows.is_empty() {
        out.out.push_str("no reruns or flaky checks\n");
    } else {
        lines(&mut out.out, &flaky::lines(&rows));
    }

    Ok(out)
}

/// `--by capacity`: how many workspaces each repo runs well. It always reads every workspace, and saves what it shows.
fn by_capacity(opts: &Options, env: &Env<'_>) -> Result<Printed, HistoryError> {
    let all = read(env, None, env.now - capacity::HISTORY_MS)?;
    let report = capacity::compute(&all, env.now);
    let mut out = Printed::default();

    if let Err(fault) = capacity::save(env.meta, &report) {
        out.err = format!("overbridge: {fault}\n");
    }
    if opts.json {
        out.out = format!("{}\n", pretty(&report));
    } else {
        let text = capacity::lines(&report);

        if text.is_empty() {
            out.out.push_str("no check runs in the last 7 days\n");
        } else {
            lines(&mut out.out, &text);
        }
    }

    Ok(out)
}

/// `--idle`: the claimed workspaces with no turn in `perf.idle-days` days.
fn idle_view(opts: &Options, env: &Env<'_>, deps: &Deps) -> Printed {
    let last = |ws: &str| {
        let mut last: Option<f64> = None;

        store::for_each_in(env.logs, ("history", ws), 0.0, Some("\"claude\""), |line| {
            if line.kind.as_deref() == Some("claude")
                && matches!(line.event.as_deref(), Some("Stop" | "UserPromptSubmit"))
                && let Some(at) = line.at
            {
                last = Some(last.map_or(at, |length| length.max(at)));
            }
        });
        last
    };
    let rows = array(perf::idle_rows(
        &deps.claims,
        &last,
        deps.idle_days,
        env.now,
    ));
    let text = if opts.json {
        pretty(&Value::Array(rows))
    } else if rows.is_empty() {
        format!(
            "no claim idle for {}+ days",
            crate::num::js_str(deps.idle_days)
        )
    } else {
        rows.iter()
            .map(|rec| {
                format!(
                    "{}: idle {}d{}",
                    text(rec, "ws"),
                    crate::num::js_str(field(rec, "idleDays")),
                    if rec.get("lastTurnAt").is_none() {
                        " (never had a turn)"
                    } else {
                        ""
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    Printed {
        out: format!("{text}\n"),
        err: String::new(),
    }
}

/// `--by total` (one summary of every workspace) and `--by commands` (its command rows).
fn by_merged(by_total: bool, opts: &Options, point: &Plan, env: &Env<'_>, rows: &[Row]) -> Printed {
    let mut out = Printed::default();
    let total = summary::merge(&rows.iter().map(|rec| &rec.summary).collect::<Vec<_>>());
    if by_total {
        if opts.json {
            out.out = format!("{}\n", pretty(&total.to_json()));
        } else {
            let denials = merge_denials(
                &rows
                    .iter()
                    .map(|rec| rec.denials.clone())
                    .collect::<Vec<_>>(),
            );
            let ws = format!("all {} workspaces", rows.len());
            lines(
                &mut out.out,
                &summary_lines(&ws, &total, &[], &denials, env.now),
            );
        }
    } else {
        let commands = array(repos::command_rows(&total.to_json()));
        let kept = filter::commands(&commands, &point.criteria);
        if opts.json {
            out.out = format!("{}\n", pretty(&Value::Array(kept)));
        } else {
            for ch in &kept {
                out.out.push_str(&command_line(ch));
                out.out.push('\n');
            }
        }
    }
    out
}

/// `--by type`: the workspaces of each work type added up, `unknown` last.
fn by_type(opts: &Options, env: &Env<'_>, rows: &[Row]) -> Printed {
    let types = rows
        .iter()
        .fold(BTreeMap::<String, Vec<&Row>>::new(), |mut types, rec| {
            let links = env.deps.and_then(|data| data.links.get(&rec.ws));
            let kind = env.deps.map_or_else(
                || work_type::UNKNOWN.to_owned(),
                |data| work_type::of(links, &data.work_types),
            );
            types.entry(kind).or_default().push(rec);
            types
        });
    let (unknown, known): (Vec<_>, Vec<_>) = types
        .into_iter()
        .partition(|(kind, _)| kind == work_type::UNKNOWN);
    let merged = known.into_iter().chain(unknown).map(|(kind, rows)| {
        let summary = summary::merge(&rows.iter().map(|rec| &rec.summary).collect::<Vec<_>>());
        (kind, rows, summary)
    });
    let mut out = Printed::default();

    if opts.json {
        let list = merged
            .map(|(kind, rows, summary)| {
                let ws = rows.iter().map(|rec| rec.ws.clone()).collect::<Vec<_>>();
                serde_json::json!({"type": kind, "workspaces": ws, "summary": summary.to_json()})
            })
            .collect();
        out.out = format!("{}\n", pretty(&Value::Array(list)));
    } else {
        for (kind, rows, summary) in merged {
            let denials = merge_denials(
                &rows
                    .iter()
                    .map(|rec| rec.denials.clone())
                    .collect::<Vec<_>>(),
            );
            let plural = if rows.len() == 1 { "" } else { "s" };
            let title = format!("type {kind} ({} workspace{plural})", rows.len());
            lines(
                &mut out.out,
                &summary_lines(&title, &summary, &[], &denials, env.now),
            );
        }
    }
    out
}

/// Runs `o` (already checked by [`plan`]) for the views folded here.
///
/// # Errors
/// A history reader thread panicked.
pub fn run(opts: &Options, point: &Plan, env: &Env<'_>) -> Result<Ran, HistoryError> {
    let by = opts.by.as_deref();
    if opts.idle {
        return Ok(env.deps.map_or(Ran::NotPorted, |data| {
            Ran::Printed(idle_view(opts, env, data))
        }));
    }
    if !ported(by) || matches!(by, Some("hooks" | "lsp")) {
        return Ok(Ran::NotPorted);
    }
    let since = opts
        .hours
        .map_or(0.0, |head| ob_time::span::hours_before(env.now, head));
    if by == Some("gh") {
        return Ok(Ran::Printed(by_gh(opts, env, since)));
    }
    if by == Some("jobs") {
        return Ok(Ran::Printed(by_jobs(opts, env, since)));
    }
    if by == Some("ci") {
        return Ok(Ran::Printed(by_ci(opts, point, env, since)));
    }
    if by == Some("cost") {
        return Ok(Ran::Printed(by_cost(opts, env, since)?));
    }
    if by == Some("asks") {
        return Ok(Ran::Printed(by_asks(opts, env, since)));
    }
    if by == Some("recommended") {
        return Ok(Ran::Printed(by_recommended(opts, env, since)));
    }
    if by == Some("errors") {
        return Ok(Ran::Printed(by_errors(opts, env, since)));
    }
    if matches!(by, Some("usage" | "machine")) {
        return Ok(Ran::Printed(by_usage(opts, env, since)));
    }
    if by == Some("capacity") {
        return Ok(Ran::Printed(by_capacity(opts, env)?));
    }
    if by == Some("flaky") {
        return Ok(Ran::Printed(by_flaky(opts, env, since)?));
    }
    if by == Some("prs") {
        let history = read(env, opts.ws.as_deref(), 0.0)?;
        return Ok(Ran::Printed(by_prs(opts, env, &history, since)));
    }
    let all = read(env, opts.ws.as_deref(), since)?;
    if by == Some("reviews") {
        return Ok(Ran::Printed(by_reviews(opts, env, &all, since)));
    }
    if by == Some("skills") {
        return Ok(Ran::Printed(by_skills(opts, env, &all, since)));
    }
    if matches!(
        by,
        Some("cache" | "blocked" | "context" | "queue" | "denials")
    ) {
        return Ok(Ran::Printed(by_records(opts, env, all, since)));
    }
    if by == Some("repo") {
        return Ok(Ran::Printed(by_repo(&all, since, opts.json)));
    }
    if by == Some("calls") || is_call_view(by) {
        return Ok(Ran::Printed(by_calls(opts, point, env, all, since)));
    }
    let rows = rows(env, &all, since);
    let mut out = Printed::default();
    if rows.is_empty() && !opts.json {
        out.err.push_str("no history yet\n");
        return Ok(Ran::Printed(out));
    }
    if by == Some("type") {
        return Ok(Ran::Printed(by_type(opts, env, &rows)));
    }
    if matches!(by, Some("total" | "commands")) {
        let merged = by_merged(by == Some("total"), opts, point, env, &rows);
        return Ok(Ran::Printed(merged));
    }
    if opts.json {
        out.out = format!(
            "{}\n",
            pretty(&Value::Array(rows.iter().map(row_json).collect()))
        );
    } else {
        for rec in &rows {
            lines(
                &mut out.out,
                &summary_lines(&rec.ws, &rec.summary, &rec.stages, &rec.denials, env.now),
            );
        }
    }
    Ok(Ran::Printed(out))
}
