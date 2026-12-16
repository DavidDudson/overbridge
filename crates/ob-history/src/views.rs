//! `overbridge history`: which view an argument list asks for, and the text or JSON it prints (`src/main.ts`, `src/history-cli.ts`).
//!
//! The views fold the history files in `<meta>/history`. A view this module does not fold yet is [`Ran::NotPorted`].

use std::path::Path;

use serde_json::{Map, Value};

use crate::call_views::{call_lines as view_lines, call_rows, call_view_json, is_call_view};
use crate::calls::{call_lines, filter_calls, recent_calls};
use crate::deps::Deps;
use crate::filter::{Criteria, filter_commands, parse_duration, parse_size};
use crate::num::num;
use crate::prices::Prices;
use crate::record::Linked;
use crate::record::{Record, WsRecords};
use crate::report::{
    command_line, denial_table_lines, field, merge_denials, repo_lines, summary_lines, text,
};
use crate::{
    blocked, cache, context_view, faults, jobs, pr_view, queue, review_report, usage_view,
};
use crate::{perf, pressure, prs, reclaims, repos, reviews, series, stages, store, summary};

/// The usage line the TypeScript command throws for a bad argument list.
pub const USAGE: &str = "usage: overbridge history [--ws name] [--hours n] [--by repo|commands|total|prs|skills|queue|usage|machine|denials|errors|reviews|patterns|output|retries|repl|chains|failures|scripts|gates|cache|blocked|hooks|jobs|calls|context] [--tool bash|repl|all] [--slower-than 1m] [--larger-than 50k] [--failed] [--retried] [--idle] [--json]";

/// Every `--by` the TypeScript command accepts.
const VIEWS: [&str; 26] = [
    "repo", "commands", "total", "prs", "skills", "queue", "usage", "machine", "denials", "errors",
    "reviews", "calls", "cache", "blocked", "hooks", "jobs", "context", "patterns", "output",
    "retries", "repl", "chains", "failures", "scripts", "gates", "",
];

/// The views folded here (`hooks` has its own module).
const PORTED: [&str; 17] = [
    "repo", "commands", "total", "hooks", "calls", "cache", "blocked", "context", "jobs", "queue",
    "denials", "errors", "skills", "prs", "reviews", "usage", "machine",
];

/// `gapMsFor(60)`: the usage gap when no deps file says otherwise.
const DEFAULT_USAGE_GAP_MS: f64 = 150_000.0;

/// Whether this crate answers `view` (`--by`, none for the per-workspace summary): it folds the view, or the TypeScript
/// command would reject it. A view that only the TypeScript command folds is not.
#[must_use]
pub fn ported(view: Option<&str>) -> bool {
    view.is_none_or(|v| PORTED.contains(&v) || is_call_view(Some(v)) || !VIEWS.contains(&v))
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
    All,
}

/// What `--by`, `--tool` and the filters mean once checked.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    pub criteria: Criteria,
    pub tool: Tool,
}

/// Checks `o` as the TypeScript command does; the error is what it throws.
///
/// # Errors
/// The usage line, with a note when a duration or size did not parse or a filter has no view to apply to.
pub fn plan(o: &Options) -> Result<Plan, String> {
    if o.hours.is_some_and(|h| h.is_nan() || h <= 0.0) {
        return Err(USAGE.to_owned());
    }
    if o.by.as_deref().is_some_and(|b| !VIEWS.contains(&b)) {
        return Err(USAGE.to_owned());
    }
    let slower = o.slower_than.as_deref().map(parse_duration);
    let larger = o.larger_than.as_deref().map(parse_size);
    let filtering =
        o.slower_than.is_some() || o.larger_than.is_some() || o.flags.failed || o.flags.retried;
    if slower == Some(None) || larger == Some(None) {
        return Err(format!(
            "{USAGE}\n--slower-than takes a duration (30s, 1m), --larger-than a character count (50k)"
        ));
    }
    let tool = match o.tool.as_deref().map(str::to_lowercase).as_deref() {
        None | Some("all") => Tool::All,
        Some("bash") => Tool::Bash,
        Some("repl") => Tool::Repl,
        Some(_) => return Err(USAGE.to_owned()),
    };
    let commands_filters = o.by.as_deref() == Some("commands")
        && o.tool.is_none()
        && !o.flags.retried
        && larger.is_none();
    if (filtering || o.tool.is_some()) && o.by.as_deref() != Some("calls") && !commands_filters {
        return Err(format!(
            "{USAGE}\nthe filters need --by calls (--by commands takes --slower-than and --failed only)"
        ));
    }
    Ok(Plan {
        criteria: Criteria {
            slower_than_ms: slower.flatten(),
            failed: o.flags.failed,
            retried: o.flags.retried,
            larger_than_chars: larger.flatten(),
        },
        tool,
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
    /// The view is folded by the TypeScript command only.
    NotPorted,
}

/// What a view reads besides the history files.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub meta: &'a Path,
    pub now: f64,
    pub prices: Option<&'a Prices>,
    /// The check queue's `max-parallel`, when configured.
    pub max_parallel: Option<f64>,
    /// Local time's offset from UTC in minutes, for the hour of a check run.
    pub utc_offset_minutes: f64,
    /// The deps file, for the links, the usage gap and the working hours.
    pub deps: Option<&'a Deps>,
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn array(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        _ => Vec::new(),
    }
}

/// One workspace's records, or every workspace's.
fn read(env: &Env<'_>, ws: Option<&str>) -> anyhow::Result<Vec<(String, Vec<Record>)>> {
    let dir = env.meta.join("history");
    match ws {
        Some(ws) => Ok(vec![(ws.to_owned(), store::read_records(&dir, ws, 0.0))]),
        None => perf::read_all(&dir),
    }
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
            let within: Vec<&Record> = records.iter().filter(|r| r.at() >= since).collect();
            let denials = array(reclaims::denials(&[WsRecords {
                ws,
                records: within.clone(),
            }]));
            Row {
                ws: ws.clone(),
                summary: summary::fold(&within, env.prices),
                stages: array(stages::to_json(&stages::per_workspace(
                    records, env.now, since, env.prices,
                ))),
                denials,
            }
        })
        .collect()
}

fn row_json(r: &Row) -> Value {
    let mut m = Map::new();
    m.insert("ws".to_owned(), Value::String(r.ws.clone()));
    m.insert("summary".to_owned(), r.summary.to_json());
    m.insert("stages".to_owned(), Value::Array(r.stages.clone()));
    m.insert("denials".to_owned(), Value::Array(r.denials.clone()));
    Value::Object(m)
}

fn lines(out: &mut String, ls: &[String]) {
    out.push_str(&ls.join("\n"));
    out.push('\n');
}

/// `--by repo`: check runs per repo, busiest first.
fn by_repo(all: &[(String, Vec<Record>)], since: f64, json: bool) -> Printed {
    let every: Vec<&Record> = all
        .iter()
        .flat_map(|(_, records)| records.iter().filter(|r| r.at() >= since))
        .collect();
    let mut list = array(repos::summarize(&every));
    list.sort_by(|a, b| {
        field(b, "ms")
            .total_cmp(&field(a, "ms"))
            .then_with(|| repos::locale_compare(text(a, "repo"), text(b, "repo")))
    });
    let mut p = Printed::default();
    if json {
        p.out = format!("{}\n", pretty(&Value::Array(list)));
    } else if list.is_empty() {
        p.err.push_str("no check runs yet\n");
    } else {
        for r in &list {
            lines(&mut p.out, &repo_lines(r));
        }
    }
    p
}

/// `--by calls` and the call views: they fold the records of the window only.
fn by_calls(
    o: &Options,
    p: &Plan,
    env: &Env<'_>,
    mut all: Vec<(String, Vec<Record>)>,
    since: f64,
) -> Printed {
    for (_, records) in &mut all {
        records.retain(|r| r.at() >= since);
    }
    let mut out = Printed::default();
    if o.by.as_deref() == Some("calls") {
        let read = recent_calls(&all, p.tool, env.now);
        let kept = filter_calls(&read, &p.criteria);
        if o.json {
            out.out = format!(
                "{}\n",
                pretty(&Value::Array(
                    kept.iter().map(crate::calls::Call::to_json).collect()
                ))
            );
        } else {
            lines(
                &mut out.out,
                &call_lines(read.len(), &kept, p.tool, &p.criteria, env.now),
            );
        }
        return out;
    }
    let view = o.by.as_deref().unwrap_or_default();
    let rows: Vec<_> = all
        .iter()
        .flat_map(|(ws, records)| call_rows(ws, records))
        .collect();
    let refs: Vec<_> = rows.iter().collect();
    if o.json {
        out.out = format!("{}\n", pretty(&call_view_json(view, &refs)));
    } else {
        lines(&mut out.out, &view_lines(view, &refs, 25));
    }
    out
}

/// `--by jobs`: per-job time from the job history the server writes.
fn by_jobs(o: &Options, env: &Env<'_>, since: f64) -> Printed {
    let dir = env.meta.join("job-history");
    let names =
        o.ws.clone()
            .map_or_else(|| store::workspaces(&dir), |ws| vec![ws]);
    let records: Vec<Record> = names
        .iter()
        .flat_map(|ws| store::read_records(&dir, ws, since))
        .collect();
    let runs: Vec<&crate::record::JobRun> = records
        .iter()
        .filter_map(|r| match r {
            Record::Job(j) => Some(j),
            _ => None,
        })
        .collect();
    let window = o.hours.map(|h| h * 3_600_000.0);
    let rows = jobs::rows(&runs, window);
    let mut out = Printed::default();
    if o.json {
        out.out = format!("{}\n", pretty(&jobs::to_json(&rows)));
    } else {
        lines(&mut out.out, &jobs::lines(&rows));
    }
    out
}

/// `--by errors`: the internal errors the engine recorded, one row per fingerprint.
fn by_errors(o: &Options, env: &Env<'_>, since: f64) -> Printed {
    let records = store::read_records(&env.meta.join("engine-errors"), "@engine", 0.0);
    let mut rows = array(reclaims::errors(&records, since));
    let mut out = Printed::default();
    if o.json {
        for row in &mut rows {
            if let Some(m) = row.as_object_mut() {
                m.remove("stack");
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
fn by_skills(o: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let summaries: Vec<summary::Summary> = all
        .iter()
        .map(|(_, records)| {
            let within: Vec<&Record> = records.iter().filter(|r| r.at() >= since).collect();
            summary::fold(&within, env.prices)
        })
        .collect();
    let total = summary::merge(&summaries.iter().collect::<Vec<_>>());
    let skills = faults::top_skills(&total);
    let mut out = Printed::default();
    if o.json {
        let list: Vec<Value> = skills
            .iter()
            .map(|(name, k)| {
                let mut m = Map::new();
                m.insert("name".to_owned(), Value::String((*name).to_owned()));
                m.insert("turns".to_owned(), num(k.turns));
                m.insert("tokens".to_owned(), num(k.tokens));
                m.insert("output".to_owned(), num(k.output));
                m.insert("usd".to_owned(), num(k.usd));
                m.insert("priced".to_owned(), num(k.priced));
                Value::Object(m)
            })
            .collect();
        out.out = format!("{}\n", pretty(&Value::Array(list)));
    } else if skills.is_empty() {
        out.out.push_str("no skill tokens yet\n");
    } else {
        let ls: Vec<String> = skills
            .iter()
            .map(|(name, k)| faults::skill_line(name, k))
            .collect();
        lines(&mut out.out, &ls);
    }
    out
}

/// `--by prs`: what each PR cost and how long it took, then the cycle time per item.
fn by_prs(o: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let windowed: Vec<Vec<&Record>> = all
        .iter()
        .map(|(_, records)| records.iter().filter(|r| r.at() >= since).collect())
        .collect();
    let linked: Vec<Linked<'_>> = all
        .iter()
        .zip(&windowed)
        .map(|((ws, _), records)| Linked {
            ws,
            records,
            links: env.deps.and_then(|d| d.links.get(ws)),
        })
        .collect();
    let rows: Vec<Value> = array(prs::rows_all(&linked, env.prices))
        .into_iter()
        .filter(|p| field(p, "turns") > 0.0 || field(p, "checkReruns") > 0.0 || o.hours.is_none())
        .collect();
    let cycles = array(prs::cycles(&linked, 0.0));
    let mut out = Printed::default();
    if o.json {
        let mut m = Map::new();
        m.insert("prs".to_owned(), Value::Array(rows));
        m.insert("cycles".to_owned(), Value::Array(cycles));
        out.out = format!("{}\n", pretty(&Value::Object(m)));
    } else {
        lines(&mut out.out, &[pr_view::text_of(&rows, &cycles)]);
    }
    out
}

/// `--by reviews`: what each mob-review reviewer found, from the review records of the window.
fn by_reviews(o: &Options, env: &Env<'_>, all: &[(String, Vec<Record>)], since: f64) -> Printed {
    let panels = reviews::panels_since(all, env.prices, since);
    let days = o.hours.map_or(30.0, |h| {
        crate::num::round_js(h * 3_600_000.0 / 86_400_000.0)
    });
    let mut out = Printed::default();
    lines(
        &mut out.out,
        &[review_report::report(&panels, days, o.json)],
    );
    out
}

/// `--by usage` and `--by machine`: every workspace's memory and CPU, or the whole machine, and Claude's limits.
fn by_usage(o: &Options, env: &Env<'_>, since: f64) -> Printed {
    let series = series::read(&env.meta.join("usage-history"));
    let gap = env.deps.map_or(DEFAULT_USAGE_GAP_MS, |d| d.usage_gap_ms);
    let hours = env.deps.and_then(|d| d.working_hours.as_ref());
    let offset = env.utc_offset_minutes;
    let limits = series::limits_view_at(&series, since, env.now, gap, hours, offset);
    let mut out = Printed::default();
    if o.by.as_deref() == Some("machine") {
        let view = series::machine_view(&series, since, env.now, gap);
        let has_limits = usage_view::has_limits(&limits);
        if o.json {
            let mut m = match view {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            if has_limits {
                m.insert("limits".to_owned(), limits);
            }
            let value = if m.is_empty() {
                Value::Null
            } else {
                Value::Object(m)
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
        .filter(|r| o.ws.as_deref().is_none_or(|ws| text(r, "ws") == ws))
        .collect();
    if o.json {
        out.out = format!("{}\n", pretty(&Value::Array(rows)));
    } else {
        lines(
            &mut out.out,
            &[usage_view::usage_text(&rows, &limits, o.ws.is_none())],
        );
    }
    out
}

/// The views folded from the records alone: cache, blocked, context, queue and denials.
fn by_records(
    o: &Options,
    env: &Env<'_>,
    mut all: Vec<(String, Vec<Record>)>,
    since: f64,
) -> Printed {
    for (_, records) in &mut all {
        records.retain(|r| r.at() >= since);
    }
    let mut out = Printed::default();
    match o.by.as_deref() {
        Some("cache") => {
            let every: Vec<&Record> = all.iter().flat_map(|(_, r)| r.iter()).collect();
            if o.json {
                out.out = format!("{}\n", pretty(&cache::to_json(&every)));
            } else {
                lines(&mut out.out, &cache::lines(&every, 25));
            }
        }
        Some("blocked") => {
            let calls: Vec<blocked::Blocked> = all
                .iter()
                .flat_map(|(ws, r)| blocked::calls(ws, r))
                .collect();
            if o.json {
                out.out = format!("{}\n", pretty(&blocked::to_json(&calls)));
            } else {
                lines(&mut out.out, &blocked::lines(&calls));
            }
        }
        Some("context") => {
            let view = context_view::view(&all);
            if o.json {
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
            if o.json {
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
            if o.json {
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

/// `--idle`: the claimed workspaces with no turn in `perf.idle-days` days.
fn idle_view(o: &Options, env: &Env<'_>, deps: &Deps) -> Printed {
    let dir = env.meta.join("history");
    let last = |ws: &str| {
        let mut last: Option<f64> = None;

        store::for_each(&dir, ws, 0.0, Some("\"claude\""), |line| {
            if line.kind.as_deref() == Some("claude")
                && matches!(line.event.as_deref(), Some("Stop" | "UserPromptSubmit"))
                && let Some(at) = line.at
            {
                last = Some(last.map_or(at, |l| l.max(at)));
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
    let text = if o.json {
        pretty(&Value::Array(rows))
    } else if rows.is_empty() {
        format!(
            "no claim idle for {}+ days",
            crate::num::js_str(deps.idle_days)
        )
    } else {
        rows.iter()
            .map(|r| {
                format!(
                    "{}: idle {}d{}",
                    text(r, "ws"),
                    crate::num::js_str(field(r, "idleDays")),
                    if r.get("lastTurnAt").is_none() {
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

/// Runs `o` (already checked by [`plan`]) for the views folded here.
///
/// # Errors
/// A history reader thread panicked.
pub fn run(o: &Options, p: &Plan, env: &Env<'_>) -> anyhow::Result<Ran> {
    let by = o.by.as_deref();
    if o.idle {
        return Ok(env
            .deps
            .map_or(Ran::NotPorted, |d| Ran::Printed(idle_view(o, env, d))));
    }
    if !ported(by) || by == Some("hooks") {
        return Ok(Ran::NotPorted);
    }
    let since = o.hours.map_or(0.0, |h| (-h).mul_add(3_600_000.0, env.now));
    if by == Some("jobs") {
        return Ok(Ran::Printed(by_jobs(o, env, since)));
    }
    if by == Some("errors") {
        return Ok(Ran::Printed(by_errors(o, env, since)));
    }
    if matches!(by, Some("usage" | "machine")) {
        return Ok(Ran::Printed(by_usage(o, env, since)));
    }
    let all = read(env, o.ws.as_deref())?;
    if by == Some("prs") {
        return Ok(Ran::Printed(by_prs(o, env, &all, since)));
    }
    if by == Some("reviews") {
        return Ok(Ran::Printed(by_reviews(o, env, &all, since)));
    }
    if by == Some("skills") {
        return Ok(Ran::Printed(by_skills(o, env, &all, since)));
    }
    if matches!(
        by,
        Some("cache" | "blocked" | "context" | "queue" | "denials")
    ) {
        return Ok(Ran::Printed(by_records(o, env, all, since)));
    }
    if by == Some("repo") {
        return Ok(Ran::Printed(by_repo(&all, since, o.json)));
    }
    if by == Some("calls") || is_call_view(by) {
        return Ok(Ran::Printed(by_calls(o, p, env, all, since)));
    }
    let rows = rows(env, &all, since);
    let mut out = Printed::default();
    if rows.is_empty() && !o.json {
        out.err.push_str("no history yet\n");
        return Ok(Ran::Printed(out));
    }
    if matches!(by, Some("total" | "commands")) {
        let total = summary::merge(&rows.iter().map(|r| &r.summary).collect::<Vec<_>>());
        if by == Some("total") {
            if o.json {
                out.out = format!("{}\n", pretty(&total.to_json()));
            } else {
                let denials =
                    merge_denials(&rows.iter().map(|r| r.denials.clone()).collect::<Vec<_>>());
                let ws = format!("all {} workspaces", rows.len());
                lines(
                    &mut out.out,
                    &summary_lines(&ws, &total, &[], &denials, env.now),
                );
            }
        } else {
            let commands = array(repos::command_rows(&total.to_json()));
            let kept = filter_commands(&commands, &p.criteria);
            if o.json {
                out.out = format!("{}\n", pretty(&Value::Array(kept)));
            } else {
                for c in &kept {
                    out.out.push_str(&command_line(c));
                    out.out.push('\n');
                }
            }
        }
        return Ok(Ran::Printed(out));
    }
    if o.json {
        out.out = format!(
            "{}\n",
            pretty(&Value::Array(rows.iter().map(row_json).collect()))
        );
    } else {
        for r in &rows {
            lines(
                &mut out.out,
                &summary_lines(&r.ws, &r.summary, &r.stages, &r.denials, env.now),
            );
        }
    }
    Ok(Ran::Printed(out))
}
