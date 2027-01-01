//! `overbridge history` answered in process, for the front ends (`ob`, `ob-mcp`) that have no deps file.
//!
//! A separate crate so that `ob-history`, which the daemon and the guard use, does not depend on `ob-config`.
//!
//! Reads the root `config.yml` prices and, for `--by queue`, the first claimed repo's cap and the local UTC offset.

// Tier-2 lints (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use ob_shellview::Vocabulary;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_gitrun::Git;
use ob_proto::state_view::{self, Record, StateError, Workspaces};
use serde::Deserialize;
use serde_json::Value;

use ob_history::ci_prices::RunnerRates;
use ob_history::cost_total::Pricing;
use ob_history::deps::{Claim, Deps, Zone};
use ob_history::ordered::Ordered;
pub use ob_history::perf::Parts;
use ob_history::prices::Prices;
use ob_history::views::{self, Env, Options, Ran};
use ob_history::{hooks, lsp, store};

mod backfill;
mod export_cmd;
mod lifecycle_query;
mod links;

pub use export_cmd::serve_export_cli;

/// None when it failed or ran out of time.
pub(crate) type Gh<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

use links::{Claimed as LinkClaim, RepoClaim, Sources};

const DEFAULT_USAGE_INTERVAL_SECONDS: f64 = 60.0;
/// `perf.idle-days` when unset.
const DEFAULT_IDLE_DAYS: f64 = 7.0;
/// The server samples at least this often.
const USAGE_PASS_MS: f64 = 10_000.0;

const GIT_LIMIT: Duration = Duration::from_secs(10);
/// How many intervals apart two samples may be and still be one stretch.
const GAP_INTERVALS: f64 = 2.5;

/// None for anything this module does not take exactly.
#[must_use]
pub(crate) fn parse(argv: &[String]) -> Option<Options> {
    let mut words = argv
        .iter()
        .flat_map(|ws_name| match ws_name.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => vec![flag, value],
            _ => vec![ws_name.as_str()],
        });
    let mut opts = Options::default();

    if words.next() != Some("history") {
        return None;
    }
    while let Some(word) = words.next() {
        match word {
            "--by" => opts.by = Some(words.next()?.to_owned()),
            "--ws" => opts.ws = Some(words.next()?.to_owned()),
            "--tool" => opts.tool = Some(words.next()?.to_owned()),
            "--slower-than" => opts.slower_than = Some(words.next()?.to_owned()),
            "--larger-than" => opts.larger_than = Some(words.next()?.to_owned()),
            "--group" => opts.group = Some(words.next()?.to_owned()),
            "--workflow" => opts.workflow = Some(words.next()?.to_owned()),
            "--job" => opts.job = Some(words.next()?.to_owned()),
            "--armada" => opts.armada = Some(words.next()?.to_owned()),
            "--hours" => {
                let hours = words.next()?.trim().parse::<f64>().ok()?;
                if !(hours > 0.0 && hours.is_finite()) {
                    return None;
                }
                opts.hours = Some(hours);
            }
            "--json" => opts.json = true,
            // Every workspace is the default here; `ob mcp` reads the flag.
            "--all" => {}
            "--idle" => opts.idle = true,
            "--failed" => opts.flags.failed = true,
            "--retried" => opts.flags.retried = true,
            _ => return None,
        }
    }
    Some(opts)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |dir| ob_history::num::to_f64(dir.as_millis()))
}

/// None of them when the file is missing or invalid.
struct Settings {
    prices: Option<Prices>,
    usage_interval_seconds: f64,
    working_hours: Option<Value>,
    idle_days: f64,
    work_types: ob_history::work_type::Labels,
    runner_rates: RunnerRates,
}

fn settings(root: &Path, vocabulary: Vocabulary) -> Settings {
    let layers =
        ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE), vocabulary).ok();
    let json = layers.as_ref().map(ob_config::RootLayers::to_json);
    let pricing = json.map_or_default(Pricing::of);

    Settings {
        runner_rates: pricing.runner_rates,
        prices: pricing.prices,
        work_types: json
            .and_then(|job| job.get("perf")?.get("workTypes").cloned())
            .and_then(|types| serde_json::from_value(types).ok())
            .unwrap_or_default(),
        usage_interval_seconds: json
            .and_then(|job| job.get("perf")?.get("usageIntervalSeconds")?.as_f64())
            .unwrap_or(DEFAULT_USAGE_INTERVAL_SECONDS),
        working_hours: json.and_then(|job| job.get("workingHours")).cloned(),
        idle_days: json
            .and_then(|job| job.get("perf")?.get("idleDays")?.as_f64())
            .unwrap_or(DEFAULT_IDLE_DAYS),
    }
}

/// The state; none without a `state.json`.
fn read_state(meta: &Path) -> Result<Option<Value>, StateError> {
    let state = state_view::read(std::fs::read_to_string(meta.join("state.json")))?;

    if let Some(state) = &state {
        validate(state)?;
    }

    Ok(state)
}

/// Refuses every wrong value a report reads, also in a workspace with no history.
fn validate(state: &Value) -> Result<(), StateError> {
    Workspaces::of(state)?
        .all()?
        .into_iter()
        .try_for_each(|record| {
            record.check()?;
            ["created", "agent"].into_iter().try_for_each(|field| {
                match record.fields().get(field) {
                    None | Some(Value::Null | Value::String(_)) => Ok(()),
                    found => Err(StateError::Shape {
                        at: format!("workspaces.{}.{field}", record.name()),
                        found: state_view::describe(found),
                        wanted: "a string",
                    }),
                }
            })
        })
}

/// Every workspace of `state`, in the order written.
fn records(state: Option<&Value>) -> Result<Vec<Record<'_>>, StateError> {
    state.map_or_else(|| Ok(Vec::new()), |state| Workspaces::of(state)?.all())
}

/// The claims of `record` as links are built from them.
fn link_repos(record: Record<'_>) -> std::io::Result<Vec<(&str, RepoClaim)>> {
    record
        .claims()
        .map_err(std::io::Error::other)?
        .into_iter()
        .map(|claim| {
            claim.branch().map_err(std::io::Error::other)?;
            claim.pr().map_err(std::io::Error::other)?;
            let read = RepoClaim::deserialize(Value::Object(claim.fields().clone()))?;

            Ok((claim.repo(), read))
        })
        .collect()
}

/// `slug` reads `owner/name` of a worktree's remote; `gh`, when given, does the PR lookups.
#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub(crate) slug: &'a dyn Fn(&Path) -> Option<String>,
    pub(crate) gh: Option<Gh<'a>>,
    pub(crate) tops: &'a Tops<'a>,
}

pub type Tops<'a> = dyn Fn(&str) -> Option<Value> + 'a;

/// For `ws`, or every workspace with history: a workspace claimed in `state.json` has links built from the claims, the top cache and the git remote, any other the saved snapshot.
///
/// Errors when `state.json` cannot be read.
fn links_of(
    meta: &Path,
    only: Option<&[String]>,
    now: f64,
    lookup: Lookup<'_>,
    keep: bool,
) -> std::io::Result<Vec<(String, Value)>> {
    let Lookup { slug, gh, tops } = lookup;
    let state = read_state(meta).map_err(std::io::Error::other)?;
    let names = only.map_or_else(
        || store::workspaces(&meta.join("history")),
        <[String]>::to_vec,
    );
    let src = Sources {
        meta,
        root: meta.parent().ok_or(std::io::ErrorKind::NotFound)?,
        slug,
        gh,
        tops,
    };
    let workspaces = records(state.as_ref()).map_err(std::io::Error::other)?;
    let held = names
        .iter()
        .filter_map(|name| {
            let record = workspaces.iter().find(|record| record.name() == name)?;

            Some(link_repos(*record).map(|repos| (name.as_str(), *record, repos)))
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let claimed: Vec<(&str, LinkClaim<'_>)> = held
        .iter()
        .map(|(name, record, repos)| {
            let claim = LinkClaim {
                repos: repos.iter().map(|(repo, claim)| (*repo, claim)).collect(),
                created: record.text("created"),
                agent: record.text("agent"),
            };

            (*name, claim)
        })
        .collect();
    let unclaimed: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| claimed.iter().all(|(held, _)| held != name))
        .collect();
    let mut read: BTreeMap<&str, Value> = claimed
        .iter()
        .map(|(name, _)| *name)
        .zip(links::read_all(&claimed, &src, now))
        .chain(backfill::run(&unclaimed, &src, now))
        .collect();

    Ok(names
        .iter()
        .filter_map(|name| {
            read.remove(name.as_str())
                .inspect(|links| {
                    // a failed write leaves the last snapshot: the links just read are still what the caller wants
                    if keep {
                        links::write_snapshot(meta, name, links).unwrap_or_default();
                    }
                })
                .or_else(|| links::snapshot(meta, name))
                .map(|links| (name.clone(), links))
        })
        .collect())
}

/// The workspaces that hold a claim; empty without a `state.json`.
fn claims(meta: &Path) -> Result<Vec<Claim>, StateError> {
    let state = read_state(meta)?;
    let marked = |record: Record<'_>, mark: &str| {
        !matches!(
            record.fields().get(mark),
            None | Some(Value::Null | Value::Bool(false))
        )
    };
    let held = records(state.as_ref())?
        .into_iter()
        .map(|record| Ok((record, !record.claims()?.is_empty())))
        .collect::<Result<Vec<_>, StateError>>()?;

    Ok(held
        .into_iter()
        .filter(|(_, claims)| *claims)
        .map(|(record, _)| Claim {
            ws: record.name().to_owned(),
            created: record.text("created").map(str::to_owned),
            paused: marked(record, "iceboxed") || marked(record, "removing"),
        })
        .collect())
}

/// The names `state.json` lists; none without one.
fn listed(meta: &Path) -> Result<Option<BTreeSet<String>>, StateError> {
    let Some(state) = read_state(meta)? else {
        return Ok(None);
    };

    Ok(Some(
        Workspaces::of(&state)?
            .all()?
            .into_iter()
            .map(|record| record.name().to_owned())
            .collect(),
    ))
}

/// `max-parallel` of the first claimed repo whose worktree exists.
fn max_parallel(
    root: &Path,
    meta: &Path,
    vocabulary: Vocabulary,
) -> Result<Option<f64>, StateError> {
    let state = read_state(meta)?;
    let dirs = records(state.as_ref())?
        .into_iter()
        .map(|record| {
            let claims = record.claims()?;

            Ok(claims
                .into_iter()
                .map(move |claim| (record.name(), claim.repo())))
        })
        .collect::<Result<Vec<_>, StateError>>()?;

    Ok(configured_parallel(
        root,
        dirs.into_iter().flatten(),
        vocabulary,
    ))
}

fn configured_parallel<'state>(
    root: &Path,
    claimed: impl Iterator<Item = (&'state str, &'state str)>,
    vocabulary: Vocabulary,
) -> Option<f64> {
    let layers =
        ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE), vocabulary).ok()?;

    for (ws, repo) in claimed {
        {
            let dir: PathBuf = root.join(ws).join(repo);

            if dir.exists() {
                let config = ob_config::load_config_file(
                    &dir.join(ob_config::CONFIG_FILE),
                    Some(repo),
                    &layers,
                    None,
                )
                .ok()?;

                return config.get("checkQueue")?.get("maxParallel")?.as_f64();
            }
        }
    }
    None
}

/// Minutes the local zone is east of UTC, honouring `TZ`; 0 when it cannot be read.
#[must_use]
pub fn local_offset_min() -> f64 {
    utc_offset_minutes(std::env::var("TZ").ok().as_deref())
}

fn utc_offset_minutes(tz: Option<&str>) -> f64 {
    f64::from(ob_time::local_offset_minutes(tz))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declined(pub String);

impl fmt::Display for Declined {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

/// Rebuilds `<meta>/perf.json`, written by rename.
///
/// # Errors
/// `state.json` cannot be read, or a view or the write failed.
pub fn fold_perf(meta: &Path, tops: &Tops<'_>, vocabulary: Vocabulary) -> Result<String, Declined> {
    fold_perf_from(meta, &store::Files(meta), tops, vocabulary)
}

/// # Errors
/// `state.json` cannot be read, or a view failed.
pub fn fold_perf_from(
    meta: &Path,
    logs: &dyn store::Logs,
    tops: &Tops<'_>,
    vocabulary: Vocabulary,
) -> Result<String, Declined> {
    fold_perf_clocked(meta, logs, tops, &now_ms, vocabulary)
}

/// [`fold_perf_from`] on a clock of the caller's.
///
/// # Errors
/// As [`fold_perf_from`].
pub fn fold_perf_clocked(
    meta: &Path,
    logs: &dyn store::Logs,
    tops: &Tops<'_>,
    clock: &dyn Fn() -> f64,
    vocabulary: Vocabulary,
) -> Result<String, Declined> {
    fold_held((meta, vocabulary), (logs, &Parts::default()), tops, clock)
}

/// [`fold_perf_from`], reading only what changed since `parts` was last used.
///
/// # Errors
/// As [`fold_perf_from`].
pub fn fold_perf_held(
    meta: &Path,
    logs: &dyn store::Logs,
    parts: &Parts,
    tops: &Tops<'_>,
    vocabulary: Vocabulary,
) -> Result<String, Declined> {
    fold_held((meta, vocabulary), (logs, parts), tops, &now_ms)
}

fn fold_held(
    (meta, vocabulary): (&Path, Vocabulary),
    (logs, parts): (&dyn store::Logs, &Parts),
    tops: &Tops<'_>,
    clock: &dyn Fn() -> f64,
) -> Result<String, Declined> {
    let root = meta
        .parent()
        .ok_or_else(|| Declined("no root".to_owned()))?;
    let now = clock();
    let settings = settings(root, vocabulary);
    let links = links_of(
        meta,
        None,
        now,
        Lookup {
            slug: &remote_slug,
            gh: None,
            tops,
        },
        false,
    )
    .map_err(|err| Declined(format!("cannot read {err}")))?;
    let damaged = |fault: StateError| Declined(fault.to_string());
    let deps = Deps {
        prices: settings.prices.clone(),
        links: Ordered::from_entries(links),
        max_parallel: max_parallel(root, meta, vocabulary).map_err(damaged)?,
        utc_offset_minutes: local_offset_min(),
        usage_gap_ms: settings.usage_interval_seconds.max(USAGE_PASS_MS / 1000.0)
            * 1000.0
            * GAP_INTERVALS,
        working_hours: settings.working_hours.clone(),
        idle_days: settings.idle_days,
        claims: claims(meta).map_err(damaged)?,
        work_types: settings.work_types,
        runner_rates: settings.runner_rates,
        listed: listed(meta).map_err(damaged)?,
        zone: Some(Zone(std::env::var("TZ").ok())),
    };
    let mut views = ob_history::perf::compute_held(logs, parts, &deps, now)
        .map_err(|err| Declined(err.to_string()))?;
    // Readers age the views from `at`, so a fold longer than their limit must not arrive stale.
    if let Some(at) = views.get_mut("at") {
        *at = ob_history::num::num(clock());
    }
    serde_json::to_string(&views).map_err(|err| Declined(err.to_string()))
}

/// No `gh` lookups. Keeps the snapshot so the stats retain a removed workspace's PRs and items.
///
/// # Errors
/// The state cannot be read: no snapshot was written.
pub fn snapshot_links(meta: &Path, ws: &str, held: Option<&Value>) -> Result<(), Declined> {
    links_of(
        meta,
        Some(&[ws.to_owned()]),
        now_ms(),
        Lookup {
            slug: &remote_slug,
            gh: None,
            tops: &|_| held.cloned(),
        },
        true,
    )
    .map(drop)
    .map_err(|err| Declined(format!("cannot read the links of {ws}: {err}")))
}

/// `overbridge review stats`'s reviewer report, priced from the root config at `root`.
///
/// # Errors
/// The history files could not be read.
pub fn review_stats(
    root: &Path,
    meta: &Path,
    window: &views::ReviewWindow<'_>,
    vocabulary: Vocabulary,
) -> Result<String, ob_history::HistoryError> {
    let priced = settings(root, vocabulary);

    views::review_stats(meta, priced.prices.as_ref(), window)
}

/// Always answers.
#[must_use]
pub fn serve_cli(argv: &[String], meta: &Path, tops: &Tops<'_>, vocabulary: Vocabulary) -> Served {
    let tz = std::env::var("TZ").ok();

    serve_logs(
        argv,
        (meta, vocabulary),
        &store::Files(meta),
        tz.as_deref(),
        tops,
    )
}

#[must_use]
pub fn serve_logs(
    argv: &[String],
    (meta, vocabulary): (&Path, Vocabulary),
    logs: &dyn store::Logs,
    tz: Option<&str>,
    tops: &Tops<'_>,
) -> Served {
    serve_ran(
        argv,
        (meta, vocabulary),
        logs,
        now_ms(),
        &Probe {
            offset: &|| Some(utc_offset_minutes(tz)),
            slug: &remote_slug,
            tops,
        },
    )
}

/// The local UTC offset is in minutes; the slug is `owner/name` of a worktree's git remote.
pub struct Probe<'a> {
    pub offset: &'a dyn Fn() -> Option<f64>,
    pub slug: &'a dyn Fn(&Path) -> Option<String>,
    pub tops: &'a Tops<'a>,
}

impl fmt::Debug for Probe<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Probe").finish_non_exhaustive()
    }
}

/// A local read.
fn remote_slug(dir: &Path) -> Option<String> {
    // `git -C` of a folder that is not there fails, so skip the process
    if !dir.is_dir() {
        return None;
    }
    let out = Git::at(dir)
        .args(["remote", "get-url", "origin"])
        .run(GIT_LIMIT)
        .ok()?
        .trimmed();

    out.ok.then(|| {
        out.stdout
            .parse::<ob_ids::GithubRepo>()
            .ok()
            .map(|repo| repo.to_string())
    })?
}

/// None on a non-zero exit or any stderr.
#[must_use]
pub fn serve_probing(
    argv: &[String],
    meta: &Path,
    now: f64,
    probe: &Probe<'_>,
    vocabulary: Vocabulary,
) -> Option<String> {
    let served = serve_ran(argv, (meta, vocabulary), &store::Files(meta), now, probe);

    (served.code == 0 && served.err.is_empty()).then_some(served.out)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Asked {
    pub argv: Vec<String>,
    pub tz: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Served {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Served {
    fn failed(message: &str) -> Self {
        Self {
            code: 1,
            out: String::new(),
            err: format!("overbridge: {message}\n"),
        }
    }
}

/// Always answers: a bad flag, usage error, unknown workspace or unreadable file is `overbridge: <message>` on stderr and exit 1.
#[must_use]
pub(crate) fn serve_ran(
    argv: &[String],
    (meta, vocabulary): (&Path, Vocabulary),
    logs: &dyn store::Logs,
    now: f64,
    probe: &Probe<'_>,
) -> Served {
    let Some(opts) = parse(argv) else {
        return Served::failed(views::USAGE);
    };
    let plan = match views::plan(&opts) {
        Ok(plan) => plan,
        Err(error) => return Served::failed(&error.to_string()),
    };

    if let Some(ws) = opts.ws.as_deref()
        && !store::workspaces(&meta.join("history"))
            .iter()
            .any(|word| word == ws)
    {
        return Served::failed(&format!("no history for {ws}"));
    }

    match answer(&opts, &plan, (meta, logs, vocabulary), now, probe) {
        Some(Ok((out, err))) => Served { code: 0, out, err },
        Some(Err(fault)) => Served::failed(&fault),
        None => Served::failed("cannot read the history files"),
    }
}

fn lsp_answer(
    opts: &Options,
    meta: &Path,
    logs: &dyn store::Logs,
    now: f64,
) -> Option<(String, String)> {
    let since = opts
        .hours
        .map_or(0.0, |hunk| ob_time::span::hours_before(now, hunk));
    let text = lsp::report(meta, logs, opts.ws.as_deref(), (since, now), opts.json).ok()?;

    Some((format!("{text}\n"), String::new()))
}

fn hooks_answer(opts: &Options, logs: &dyn store::Logs, now: f64) -> Option<(String, String)> {
    let since = opts
        .hours
        .map_or(0.0, |hunk| ob_time::span::hours_before(now, hunk));
    let text = hooks::report(logs, opts.ws.as_deref(), since, opts.json).ok()?;

    Some((format!("{text}\n"), String::new()))
}

/// Read only for the `prs` and `type` views.
fn pr_links(
    opts: &Options,
    meta: &Path,
    now: f64,
    probe: &Probe<'_>,
) -> Result<Vec<(String, Value)>, String> {
    if matches!(opts.by.as_deref(), Some("prs" | "type")) && !opts.idle {
        links_of(
            meta,
            opts.ws.clone().map(|ws| vec![ws]).as_deref(),
            now,
            Lookup {
                slug: probe.slug,
                gh: None,
                tops: probe.tops,
            },
            false,
        )
        .map_err(|fault| fault.to_string())
    } else {
        Ok(Vec::new())
    }
}

type Held = (Vec<Claim>, Option<f64>, Option<BTreeSet<String>>);

/// What a view reads from `state.json`: the claims, the queue's size and the listed names.
fn held(
    opts: &Options,
    root: &Path,
    meta: &Path,
    vocabulary: Vocabulary,
) -> Result<Held, StateError> {
    let claims = if opts.idle { claims(meta)? } else { Vec::new() };
    let max_parallel = if opts.by.as_deref() == Some("queue") {
        max_parallel(root, meta, vocabulary)?
    } else {
        None
    };

    Ok((claims, max_parallel, listed(meta)?))
}

/// None when a history file cannot be read; the error names what is wrong in `state.json`.
fn answer(
    opts: &Options,
    plan: &views::Plan,
    (meta, logs, vocabulary): (&Path, &dyn store::Logs, Vocabulary),
    now: f64,
    probe: &Probe<'_>,
) -> Option<Result<(String, String), String>> {
    let root = meta.parent()?;

    if opts.by.as_deref() == Some("hooks") && !opts.idle {
        return hooks_answer(opts, logs, now).map(Ok);
    }
    if opts.by.as_deref() == Some("lsp") && !opts.idle {
        return lsp_answer(opts, meta, logs, now).map(Ok);
    }
    let settings = settings(root, vocabulary);
    let queue = opts.by.as_deref() == Some("queue");
    let zoned = queue
        || (settings.working_hours.is_some()
            && matches!(opts.by.as_deref(), Some("usage" | "machine")));
    let read = held(opts, root, meta, vocabulary)
        .map_err(|fault| fault.to_string())
        .and_then(|held| Ok((held, pr_links(opts, meta, now, probe)?)));
    let ((claims, max_parallel, listed), links) = match read {
        Ok(read) => read,
        Err(fault) => return Some(Err(fault)),
    };
    let utc_offset_minutes = if zoned { (probe.offset)()? } else { 0.0 };
    let deps = Deps {
        prices: settings.prices.clone(),
        links: Ordered::from_entries(links),
        max_parallel,
        utc_offset_minutes,
        usage_gap_ms: settings.usage_interval_seconds.max(USAGE_PASS_MS / 1000.0)
            * 1000.0
            * GAP_INTERVALS,
        working_hours: settings.working_hours.clone(),
        idle_days: settings.idle_days,
        claims,
        work_types: settings.work_types.clone(),
        runner_rates: settings.runner_rates.clone(),
        listed,
        zone: None,
    };
    let env = Env {
        meta,
        logs,
        now,
        prices: settings.prices.as_ref(),
        max_parallel,
        utc_offset_minutes,
        deps: Some(&deps),
    };

    match views::run(opts, plan, &env).ok()? {
        Ran::Printed(printed) => Some(Ok((printed.out, printed.err))),
        Ran::NotPorted => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[rstest]
    #[case("history", true)]
    #[case("history --by hooks --json", true)]
    #[case("history --by calls --tool bash --slower-than 1m --failed", true)]
    #[case("history --hours 0", false)]
    #[case("history --hours abc", false)]
    #[case("history --ws", false)]
    #[case("history --by", false)]
    #[case("history --unknown", false)]
    #[case("history --by=hooks", true)]
    #[case("history --hours=2 --ws=a=b", true)]
    #[case("history x=y", false)]
    #[case("status", false)]
    fn parses_only_what_it_takes(#[case] line: &str, #[case] taken: bool) {
        assert_eq!(parse(&words(line)).is_some(), taken);
    }

    #[test]
    fn flags_land_in_the_options() {
        let opts = parse(&words(
            "history --by calls --ws a --hours 2.5 --json --idle --retried",
        ))
        .unwrap();

        assert_eq!(
            (
                opts.by.as_deref(),
                opts.ws.as_deref(),
                opts.hours,
                opts.json,
                opts.idle,
                opts.flags.retried,
                opts.flags.failed
            ),
            (Some("calls"), Some("a"), Some(2.5), true, true, true, false)
        );
    }

    #[rstest]
    #[case::bad_view("history --by nonsense", views::USAGE)]
    #[case::bad_hours("history --hours 0", views::USAGE)]
    #[case::unknown_flag("history --unknown", views::USAGE)]
    #[case::unknown_ws("history --ws nosuch", "no history for nosuch")]
    fn a_bad_call_is_the_errors_line_and_exit_1(#[case] line: &str, #[case] message: &str) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("history")).unwrap();
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
            tops: &|_| None,
        };

        assert_eq!(
            serve_ran(
                &words(line),
                (&meta, ob_provider_all::PROVIDERS.vocabulary()),
                &store::Files(&meta),
                1_000.0,
                &probe
            ),
            Served {
                code: 1,
                out: String::new(),
                err: format!("overbridge: {message}\n")
            }
        );
    }

    #[test]
    fn by_type_groups_workspaces_by_their_links_and_the_configured_labels() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        for sub in ["history", "links"] {
            std::fs::create_dir_all(meta.join(sub)).unwrap();
        }
        std::fs::write(
            dir.path().join("config.yml"),
            "perf:\n  work-types:\n    debt: [tech-debt]\n",
        )
        .unwrap();
        for (ws, item) in [
            ("a", r#"{"title": "feat(x): a"}"#),
            ("b", r#"{"title": "Split it", "labels": ["tech-debt"]}"#),
            ("c", r#"{"title": "No prefix"}"#),
            ("d", r#"{"title": "feat: d"}"#),
        ] {
            std::fs::write(
                meta.join(format!("history/{ws}.jsonl")),
                r#"{"kind":"check","at":1,"repo":"r","command":"t","cls":"test","queuedMs":5,"runMs":100,"exit":1}
"#,
            )
            .unwrap();
            std::fs::write(
                meta.join(format!("links/{ws}.json")),
                format!(r#"{{"v":1,"ws":"{ws}","repos":[],"items":[{item}]}}"#),
            )
            .unwrap();
        }
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
            tops: &|_| None,
        };

        let served = serve_ran(
            &words("history --by type --json"),
            (&meta, ob_provider_all::PROVIDERS.vocabulary()),
            &store::Files(&meta),
            1_000.0,
            &probe,
        );
        let types: Value = serde_json::from_str(&served.out).unwrap();
        let grouped: Vec<_> = types
            .as_array()
            .unwrap()
            .iter()
            .map(|group| {
                let tally = &group["summary"]["checks"]["test"];
                (
                    group["type"].as_str().unwrap(),
                    group["workspaces"].to_string(),
                    [&tally["ms"], &tally["queuedMs"], &tally["failed"]].map(ToString::to_string),
                )
            })
            .collect();

        assert_eq!(
            grouped,
            [
                (
                    "debt",
                    r#"["b"]"#.to_owned(),
                    ["100", "5", "1"].map(str::to_owned)
                ),
                (
                    "feat",
                    r#"["a","d"]"#.to_owned(),
                    ["200", "10", "2"].map(str::to_owned)
                ),
                (
                    "unknown",
                    r#"["c"]"#.to_owned(),
                    ["100", "5", "1"].map(str::to_owned)
                ),
            ]
        );
    }

    #[test]
    fn by_ci_prices_the_recorded_jobs_with_the_configured_rates() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            dir.path().join("config.yml"),
            "runner-rates:\n  big-box:\n    usd-per-minute: 0.5\n    vcpus: 16\n",
        )
        .unwrap();
        let job = ob_job::ci::Job {
            repo: "app".to_owned(),
            slug: "o/app".to_owned(),
            ws: "a".to_owned(),
            pr: None,
            branch: "1-x".to_owned(),
            run: 9,
            job: 1,
            workflow: "CI".to_owned(),
            name: "test".to_owned(),
            labels: vec!["big-box".to_owned()],
            attempt: 1,
            started_ms: Some(0),
            ended_ms: Some(120_000),
            result: "success".to_owned(),
            private: Some(true),
        };
        ob_job::ci::append(&meta, vec![job], ob_job::ci::CI_JOBS_MAX_BYTES).unwrap();
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
            tops: &|_| None,
        };

        let served = serve_ran(
            &words("history --by ci --group job --workflow CI --job test --json"),
            (&meta, ob_provider_all::PROVIDERS.vocabulary()),
            &store::Files(&meta),
            1_000.0,
            &probe,
        );
        let got: Value = serde_json::from_str(&served.out).unwrap();

        assert_eq!(
            got["rows"],
            serde_json::json!([{"key": "CI / test", "runs": 1, "jobs": 1, "billedMinutes": 2,
                "vcpuMinutes": 32, "usd": 1, "notPriced": 0}])
        );
    }

    #[rstest::rstest]
    #[case::whole(false)]
    #[case::cut(true)]
    fn by_cost_marks_a_total_whose_history_was_cut(#[case] cut: bool) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        let history = meta.join("history");
        std::fs::create_dir_all(&history).unwrap();
        let file = history.join("w1.jsonl");
        std::fs::write(
            &file,
            "{\"kind\":\"claude\",\"event\":\"UserPromptSubmit\",\"at\":100}\n\
             {\"kind\":\"claude\",\"event\":\"UserPromptSubmit\",\"at\":200}\n\
             {\"kind\":\"claude\",\"event\":\"Stop\",\"at\":300}\n",
        )
        .unwrap();
        if cut {
            ob_fs::cut_to_newest_half(&file).unwrap();
        }
        let job = ob_job::ci::Job {
            repo: "app".to_owned(),
            slug: "o/app".to_owned(),
            ws: "w1".to_owned(),
            pr: None,
            branch: "1-x".to_owned(),
            run: 1,
            job: 1,
            workflow: "CI".to_owned(),
            name: "test".to_owned(),
            labels: vec!["ubuntu-latest".to_owned()],
            attempt: 1,
            started_ms: Some(100),
            ended_ms: Some(200),
            result: "success".to_owned(),
            private: None,
        };
        ob_job::ci::append(&meta, vec![job], ob_job::ci::CI_JOBS_MAX_BYTES).unwrap();
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
            tops: &|_| None,
        };

        let served = serve_ran(
            &words("history --by cost --json"),
            (&meta, ob_provider_all::PROVIDERS.vocabulary()),
            &store::Files(&meta),
            1_000.0,
            &probe,
        );
        let got: Value = serde_json::from_str(&served.out).unwrap();

        // no tokens were recorded, so the cost is partial either way: only the time side tells a cut from a gap
        assert_eq!(got["total"]["time"]["partial"], cut);
    }

    #[test]
    fn an_empty_history_says_so_on_stderr_and_exits_0() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("history")).unwrap();
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
            tops: &|_| None,
        };

        assert_eq!(
            serve_ran(
                &words("history"),
                (&meta, ob_provider_all::PROVIDERS.vocabulary()),
                &store::Files(&meta),
                1_000.0,
                &probe
            ),
            Served {
                code: 0,
                out: String::new(),
                err: "no history yet\n".into()
            }
        );
    }

    #[test]
    fn a_wrong_shaped_claim_is_named() {
        let meta = tempfile::tempdir().expect("meta");
        let state = r#"{"workspaces":{"w":{"repos":{"app":1}}}}"#;
        std::fs::write(meta.path().join("state.json"), state).expect("state");

        assert_eq!(
            claims(meta.path()).err().map(|fault| fault.to_string()),
            Some("state.json: workspaces.w.repos.app is a number, not a mapping".to_owned())
        );
    }

    #[test]
    fn a_wrong_shaped_workspace_or_pr_is_named() {
        let meta = tempfile::tempdir().expect("meta");
        let state = r#"{"workspaces":{"w":1}}"#;
        std::fs::write(meta.path().join("state.json"), state).expect("state");
        let unlisted = listed(meta.path()).err().map(|fault| fault.to_string());
        let claim = serde_json::json!({"workspaces":{"w":{"repos":{"app":{"pr":"7"}}}}});
        let linked = records(Some(&claim))
            .expect("records")
            .into_iter()
            .find_map(|record| link_repos(record).err())
            .map(|fault| fault.to_string());

        assert_eq!(
            [unlisted, linked],
            [
                Some("state.json: workspaces.w is a number, not a mapping".to_owned()),
                Some(
                    "state.json: workspaces.w.repos.app.pr is a string, not a PR number".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_wrong_shaped_field_fails_the_read() {
        let meta = tempfile::tempdir().expect("meta");
        let read = |state: &str| {
            std::fs::write(meta.path().join("state.json"), state).expect("state");
            read_state(meta.path()).err().map(|fault| fault.to_string())
        };

        assert_eq!(
            [
                read(r#"{"workspaces":{"w":{"agent":false}}}"#),
                read(r#"{"workspaces":{"w":{"repos":{"app":{"pr":"7"}}}}}"#),
            ],
            [
                Some("state.json: workspaces.w.agent is a boolean, not a string".to_owned()),
                Some(
                    "state.json: workspaces.w.repos.app.pr is a string, not a PR number".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_damaged_state_is_reported() {
        let meta = tempfile::tempdir().expect("meta");
        std::fs::write(meta.path().join("state.json"), "not json").expect("state");
        let faults = [
            claims(meta.path()).err(),
            listed(meta.path()).err(),
            max_parallel(
                meta.path(),
                meta.path(),
                ob_provider_all::PROVIDERS.vocabulary(),
            )
            .err(),
        ]
        .map(|fault| fault.map(|fault| fault.to_string()));

        assert_eq!(
            faults,
            [(); 3].map(|()| Some("state.json: expected ident at line 1 column 2".to_owned()))
        );
    }
}
