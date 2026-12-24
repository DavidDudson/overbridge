//! `overbridge history` answered in process, for the front ends (`ob`, `ob-mcp`) that have no deps file.
//!
//! A crate of its own so that `ob-history`, which the daemon and the guard use, does not depend on `ob-config`.
//!
//! The deps the TypeScript command reads from config and state are read here: the root `config.yml` prices, and for
//! `--by queue` the cap of the first claimed repo and the local UTC offset. A call this module cannot answer exactly
//! as the TypeScript command does (an unknown flag, a bad value, an unported view, any error) is `None`, so the caller
//! runs the TypeScript command and its text stays the CLI's own.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;

use ob_history::deps::{Claim, Deps};
use ob_history::ordered::Ordered;
use ob_history::prices::Prices;
use ob_history::views::{self, Env, Options, Ran};
use ob_history::{hooks, lsp, store};
use ob_proto::gui::TaskCounts;

mod export_cmd;
mod links;

pub use export_cmd::serve_export_cli;

/// Runs `gh` with these arguments and returns its stdout, none when it failed or ran out of time.
pub(crate) type Gh<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

use links::{Claimed as LinkClaim, RepoClaim, Sources};

/// `DEFAULT_USAGE_INTERVAL_SECONDS`.
const DEFAULT_USAGE_INTERVAL_SECONDS: f64 = 60.0;
/// `perf.idle-days` when unset.
const DEFAULT_IDLE_DAYS: f64 = 7.0;
/// `USAGE_PASS_MS`: the server samples at least this often.
const USAGE_PASS_MS: f64 = 10_000.0;
/// `GAP_INTERVALS`: how many intervals apart two samples may be and still be one stretch.
const GAP_INTERVALS: f64 = 2.5;

/// The words of `history ...` as an `Options`, or none for anything this module does not take exactly.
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
            "--hours" => {
                let hours = words.next()?.trim().parse::<f64>().ok()?;
                if !(hours > 0.0 && hours.is_finite()) {
                    return None;
                }
                opts.hours = Some(hours);
            }
            "--json" => opts.json = true,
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

/// The root settings the views read (`rootPerf`): none of them when the file is missing or invalid.
struct Settings {
    prices: Option<Prices>,
    usage_interval_seconds: f64,
    working_hours: Option<Value>,
    idle_days: f64,
}

fn settings(root: &Path) -> Settings {
    let layers = ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE)).ok();
    let json = layers.as_ref().map(ob_config::RootLayers::to_json);
    let prices = json
        .and_then(|job| job.get("prices"))
        .filter(|text| text.as_object().is_some_and(|found| !found.is_empty()))
        .and_then(|text| serde_json::from_value(text.clone()).ok());

    Settings {
        prices,
        usage_interval_seconds: json
            .and_then(|job| job.get("perf")?.get("usageIntervalSeconds")?.as_f64())
            .unwrap_or(DEFAULT_USAGE_INTERVAL_SECONDS),
        working_hours: json.and_then(|job| job.get("workingHours")).cloned(),
        idle_days: json
            .and_then(|job| job.get("perf")?.get("idleDays")?.as_f64())
            .unwrap_or(DEFAULT_IDLE_DAYS),
    }
}

#[derive(Deserialize)]
struct State {
    #[serde(default)]
    workspaces: Ordered<Claimed>,
}

#[derive(Deserialize)]
struct Claimed {
    #[serde(default)]
    repos: Ordered<RepoClaim>,
    created: Option<String>,
    agent: Option<String>,
    iceboxed: Option<Value>,
    removing: Option<Value>,
}

/// How links reach outside the files: `slug` reads `owner/name` of a worktree's remote, and `gh`, when given, runs `gh` for the PR lookups.
#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub(crate) slug: &'a dyn Fn(&Path) -> Option<String>,
    pub(crate) gh: Option<Gh<'a>>,
}

/// The links of each workspace `--by prs` reads (`ws`, or every workspace with history): a workspace claimed in
/// `state.json` has its links built from the claims, the top cache and the repo's git remote, any other the saved
/// snapshot. An error when `state.json` cannot be read.
fn links_of(
    meta: &Path,
    ws: Option<&str>,
    now: f64,
    lookup: Lookup<'_>,
    keep: bool,
) -> std::io::Result<Vec<(String, Value)>> {
    let Lookup { slug, gh } = lookup;
    let state: Option<State> = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => Some(serde_json::from_str(&text)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let names = ws.map_or_else(
        || store::workspaces(&meta.join("history")),
        |ws| vec![ws.to_owned()],
    );
    let src = Sources {
        meta,
        root: meta.parent().ok_or(std::io::ErrorKind::NotFound)?,
        slug,
        gh,
    };
    let mut out = Vec::new();

    for name in names {
        let claimed = state
            .as_ref()
            .and_then(|state_ref| state_ref.workspaces.get(&name));

        if let Some(ch) = claimed {
            let claim = LinkClaim {
                repos: ch.repos.iter().collect(),
                created: ch.created.as_deref(),
                agent: ch.agent.as_deref(),
            };

            let links = links::read_links(&name, &claim, &src, now);

            // a failed write leaves the last snapshot: the links just read are still what the caller wants
            if keep {
                links::write_snapshot(meta, &name, &links).unwrap_or_default();
            }
            out.push((name.clone(), links));
        } else if let Some(links) = links::snapshot(meta, &name) {
            out.push((name, links));
        }
    }
    Ok(out)
}

/// `idleFromState`'s list: the workspaces that hold a repo, none when `state.json` cannot be read.
fn claims(meta: &Path) -> Option<Vec<Claim>> {
    let state: State =
        serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).ok()?).ok()?;
    let truthy =
        |value: &Option<Value>| !matches!(value, None | Some(Value::Null | Value::Bool(false)));

    Some(
        state
            .workspaces
            .iter()
            .filter(|(_, word)| word.repos.iter().next().is_some())
            .map(|(ws, word)| Claim {
                ws: ws.to_owned(),
                created: word.created.clone(),
                paused: truthy(&word.iceboxed) || truthy(&word.removing),
            })
            .collect(),
    )
}

/// The check queue's `max-parallel` from the first claimed repo whose worktree exists (`maxParallelOf`).
fn max_parallel(root: &Path, meta: &Path) -> Option<f64> {
    let state: State =
        serde_json::from_str(&std::fs::read_to_string(meta.join("state.json")).ok()?).ok()?;
    let layers = ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE)).ok()?;

    for (ws, claimed) in state.workspaces.iter() {
        for (repo, _) in claimed.repos.iter() {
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

/// Local time's offset from UTC in minutes now, from `date +%z`; only the queue view reads it.
fn utc_offset_minutes() -> Option<f64> {
    let out = Command::new("date")
        .arg("+%z")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    let sign = match text.as_bytes().first()? {
        b'+' => 1.0,
        b'-' => -1.0,
        _ => return None,
    };
    let digits = text.get(1..)?;

    if digits.len() != 4 {
        return None;
    }
    let hours: f64 = digits.get(..2)?.parse().ok()?;
    let minutes: f64 = digits.get(2..)?.parse().ok()?;

    Some(sign * hours.mul_add(60.0, minutes))
}

/// Why `refresh_perf` or `snapshot_links` wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declined(pub String);

impl fmt::Display for Declined {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

/// Sums the task rows of one state record. The caller supplies it: the rules live in `ob-task`, a layer this crate cannot
/// depend on.
pub type CountTasks = fn(&[Value]) -> Option<TaskCounts>;

/// Every workspace of `state.json` with its task counts; empty without the file. An error when it cannot be read, so a
/// live workspace is never taken for a removed one.
fn task_counts(
    meta: &Path,
    count: CountTasks,
) -> std::io::Result<Vec<(String, Option<TaskCounts>)>> {
    let state: Option<Value> = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => Some(serde_json::from_str(&text)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let workspaces = state
        .as_ref()
        .and_then(|state| state.get("workspaces"))
        .and_then(Value::as_object);

    Ok(workspaces
        .into_iter()
        .flatten()
        .map(|(ws, record)| {
            let rows = record.get("tasks").and_then(Value::as_array);

            (ws.clone(), rows.and_then(|rows| count(rows)))
        })
        .collect())
}

/// Rebuild `<meta>/perf.json` as `refreshPerf` does (`src/perf-cache.ts`).
///
/// The deps the TypeScript side reads (root prices and settings, the links of every workspace with history, claims, the queue cap) are read here, then every view is computed and written by rename.
///
/// # Errors
/// `state.json` cannot be read, or a view or the write failed.
pub fn refresh_perf(meta: &Path, count: CountTasks) -> Result<(), Declined> {
    let root = meta
        .parent()
        .ok_or_else(|| Declined("no root".to_owned()))?;
    let now = now_ms();
    let settings = settings(root);
    let links = links_of(
        meta,
        None,
        now,
        Lookup {
            slug: &remote_slug,
            gh: None,
        },
        false,
    )
    .map_err(|err| Declined(format!("cannot read state.json: {err}")))?;
    let deps = Deps {
        prices: settings.prices.clone(),
        links: Ordered::from_entries(links),
        max_parallel: max_parallel(root, meta),
        utc_offset_minutes: utc_offset_minutes().unwrap_or_default(),
        usage_gap_ms: settings.usage_interval_seconds.max(USAGE_PASS_MS / 1000.0)
            * 1000.0
            * GAP_INTERVALS,
        working_hours: settings.working_hours.clone(),
        idle_days: settings.idle_days,
        claims: claims(meta).unwrap_or_default(),
        tasks: Ordered::from_entries(
            task_counts(meta, count)
                .map_err(|err| Declined(format!("cannot read state.json: {err}")))?,
        ),
    };
    let views =
        ob_history::perf::compute(meta, &deps, now).map_err(|err| Declined(err.to_string()))?;
    let text = serde_json::to_string(&views).map_err(|err| Declined(err.to_string()))?;

    std::fs::create_dir_all(meta)
        .map_err(|err| Declined(format!("cannot create {}: {err}", meta.display())))?;
    ob_fs::write_atomic_mode(&meta.join("perf.json"), text.as_bytes(), 0o600)
        .map_err(|err| Declined(format!("cannot write perf.json: {err}")))
}

/// Read the links of workspace `ws` now and keep them as its snapshot (`snapshotLinks` of `src/stats-links.ts` with no `gh` lookups), so the
/// stats keep a removed workspace's PRs and items.
///
/// # Errors
/// The state cannot be read: no snapshot was written.
pub fn snapshot_links(meta: &Path, ws: &str) -> Result<(), Declined> {
    links_of(
        meta,
        Some(ws),
        now_ms(),
        Lookup {
            slug: &remote_slug,
            gh: None,
        },
        true,
    )
    .map(drop)
    .map_err(|err| {
        Declined(format!(
            "cannot read state.json for the links of {ws}: {err}"
        ))
    })
}

/// `overbridge review stats`'s reviewer report: the history under `meta` priced from the root config at `root`.
///
/// # Errors
/// The history files could not be read.
pub fn review_stats(
    root: &Path,
    meta: &Path,
    window: &views::ReviewWindow<'_>,
) -> Result<String, ob_history::HistoryError> {
    let priced = settings(root);

    views::review_stats(meta, priced.prices.as_ref(), window)
}

/// What `ob history` prints for `argv`: stdout, stderr and the exit code, always answered.
#[must_use]
pub fn serve_cli(argv: &[String], meta: &Path) -> Served {
    serve_ran(
        argv,
        meta,
        now_ms(),
        &Probe {
            offset: &utc_offset_minutes,
            slug: &remote_slug,
        },
    )
}

/// What [`serve_probing`] reads from the machine: the local UTC offset (minutes), and `owner/name` of the git remote of a worktree.
pub struct Probe<'a> {
    pub offset: &'a dyn Fn() -> Option<f64>,
    pub slug: &'a dyn Fn(&Path) -> Option<String>,
}

impl fmt::Debug for Probe<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Probe").finish_non_exhaustive()
    }
}

/// `slugOfDir`: the `origin` remote of the repo checked out in `dir`, a local read.
fn remote_slug(dir: &Path) -> Option<String> {
    // `git -C` of a folder that is not there fails, so skip the process
    if !dir.is_dir() {
        return None;
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["remote", "get-url", "origin"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    out.status
        .success()
        .then(|| links::owner_repo(String::from_utf8_lossy(&out.stdout).trim()))?
}

/// What `history` prints on stdout for `argv` with the machine reads given, or none when the TypeScript command must answer.
#[must_use]
pub fn serve_probing(argv: &[String], meta: &Path, now: f64, probe: &Probe<'_>) -> Option<String> {
    let served = serve_ran(argv, meta, now, probe);

    (served.code == 0 && served.err.is_empty()).then_some(served.out)
}

/// What the command prints and how it exits: the whole answer of `overbridge history`, errors included.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// [`serve_probing`] that always answers: a bad flag, a usage error, an unknown workspace or an unreadable file is the
/// `overbridge: <message>` line on stderr and exit 1, as `overbridge: <message>` and exit 1.
#[must_use]
pub(crate) fn serve_ran(argv: &[String], meta: &Path, now: f64, probe: &Probe<'_>) -> Served {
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

    match answer(&opts, &plan, meta, now, probe) {
        Some((out, err)) => Served { code: 0, out, err },
        None => Served::failed("cannot read the history files"),
    }
}

/// The `lsp` view's stdout and stderr.
fn lsp_answer(opts: &Options, meta: &Path, now: f64) -> Option<(String, String)> {
    let since = opts
        .hours
        .map_or(0.0, |hunk| (-hunk).mul_add(3_600_000.0, now));
    let text = lsp::report(meta, opts.ws.as_deref(), since, now, opts.json).ok()?;

    Some((format!("{text}\n"), String::new()))
}

/// The `hooks` view's stdout and stderr.
fn hooks_answer(opts: &Options, meta: &Path, now: f64) -> Option<(String, String)> {
    let since = opts
        .hours
        .map_or(0.0, |hunk| (-hunk).mul_add(3_600_000.0, now));
    let text = hooks::report(meta, opts.ws.as_deref(), since, opts.json).ok()?;

    Some((format!("{text}\n"), String::new()))
}

/// The workspaces' PR links, read only for the `prs` view.
fn pr_links(
    opts: &Options,
    meta: &Path,
    now: f64,
    probe: &Probe<'_>,
) -> Option<Vec<(String, Value)>> {
    if opts.by.as_deref() == Some("prs") && !opts.idle {
        links_of(
            meta,
            opts.ws.as_deref(),
            now,
            Lookup {
                slug: probe.slug,
                gh: None,
            },
            false,
        )
        .ok()
    } else {
        Some(Vec::new())
    }
}

/// The stdout and stderr of a view, none when a file it needs cannot be read.
fn answer(
    opts: &Options,
    plan: &views::Plan,
    meta: &Path,
    now: f64,
    probe: &Probe<'_>,
) -> Option<(String, String)> {
    let root = meta.parent()?;

    if opts.by.as_deref() == Some("hooks") && !opts.idle {
        return hooks_answer(opts, meta, now);
    }
    if opts.by.as_deref() == Some("lsp") && !opts.idle {
        return lsp_answer(opts, meta, now);
    }
    let settings = settings(root);
    let queue = opts.by.as_deref() == Some("queue");
    let zoned = queue
        || (settings.working_hours.is_some()
            && matches!(opts.by.as_deref(), Some("usage" | "machine")));
    let claims = if opts.idle { claims(meta)? } else { Vec::new() };
    let links = pr_links(opts, meta, now, probe)?;
    let max_parallel = if queue {
        max_parallel(root, meta)
    } else {
        None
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
        tasks: Ordered::default(),
    };
    let env = Env {
        meta,
        now,
        prices: settings.prices.as_ref(),
        max_parallel,
        utc_offset_minutes,
        deps: Some(&deps),
    };

    match views::run(opts, plan, &env).ok()? {
        Ran::Printed(printed) => Some((printed.out, printed.err)),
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
    fn a_state_file_that_cannot_be_read_is_an_error_not_an_empty_census() {
        let dir = tempfile::tempdir().unwrap();
        let census = || {
            task_counts(dir.path(), |_| None)
                .map(|rows| rows.len())
                .ok()
        };

        assert_eq!(census(), Some(0));
        std::fs::write(dir.path().join("state.json"), "{torn").unwrap();
        assert_eq!(census(), None);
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
        };

        assert_eq!(
            serve_ran(&words(line), &meta, 1_000.0, &probe),
            Served {
                code: 1,
                out: String::new(),
                err: format!("overbridge: {message}\n")
            }
        );
    }

    #[test]
    fn an_empty_history_says_so_on_stderr_and_exits_0() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("history")).unwrap();
        let probe = Probe {
            offset: &|| Some(0.0),
            slug: &|_| None,
        };

        assert_eq!(
            serve_ran(&words("history"), &meta, 1_000.0, &probe),
            Served {
                code: 0,
                out: String::new(),
                err: "no history yet\n".into()
            }
        );
    }
}
