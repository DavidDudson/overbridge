//! `ob-history`: `overbridge history` over the history files, for the views folded natively.
//!
//! Exit 3 means "not ported": this binary does not fold the view.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use ob_history::views::{self, Env, Options, Ran};

/// Exit code for a view this binary does not fold.
const NOT_PORTED: u8 = 3;

/// The filters that take no value.
#[derive(Debug, clap::Args)]
struct CallFlags {
    /// Only calls that failed.
    #[arg(long)]
    failed: bool,
    /// Only calls that were retried.
    #[arg(long)]
    retried: bool,
}

#[derive(Debug, Parser)]
#[command(name = "ob-history", about = "Fold the overbridge history files")]
struct Args {
    /// Which view; the default is the per-workspace summary.
    #[arg(long)]
    by: Option<String>,
    /// Only this workspace.
    #[arg(long)]
    ws: Option<String>,
    /// Only the last N hours.
    #[arg(long)]
    hours: Option<f64>,
    /// JSON instead of text.
    #[arg(long)]
    json: bool,
    /// The claimed workspaces with no recent turn.
    #[arg(long)]
    idle: bool,
    /// `--by calls`: which tool's calls.
    #[arg(long)]
    tool: Option<String>,
    /// Calls slower than this (30s, 1m).
    #[arg(long)]
    slower_than: Option<String>,
    /// Calls with more output than this (50k).
    #[arg(long)]
    larger_than: Option<String>,
    /// `--by ci`: ws, workflow, job or check.
    #[arg(long)]
    group: Option<String>,
    /// `--by ci`: only this workflow.
    #[arg(long)]
    workflow: Option<String>,
    /// `--by ci`: only this job.
    #[arg(long)]
    job: Option<String>,
    /// `--by cost`: only this armada's workspaces.
    #[arg(long)]
    armada: Option<String>,
    #[command(flatten)]
    calls: CallFlags,
    /// The meta directory; default `<OVERBRIDGE_ROOT or ~/workspaces>/.overbridge`.
    #[arg(long)]
    meta: Option<PathBuf>,
    /// The deps file (`ob-history perf --deps`): the price table the views read.
    #[arg(long)]
    deps: Option<PathBuf>,
    /// The current time in epoch ms, for tests.
    #[arg(long)]
    now_ms: Option<f64>,
}

fn meta_dir(arg: Option<PathBuf>) -> Option<PathBuf> {
    arg.or_else(|| {
        let root = ob_fs::find_root(
            std::env::var_os("OVERBRIDGE_ROOT").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )?;
        Some(root.join(".overbridge"))
    })
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |data| ob_history::num::to_f64(data.as_millis()))
}

/// The value of `--by` in a raw argument list, read before clap so flags of an unported view cannot fail the parse.
fn requested_view(argv: &[String]) -> Option<&str> {
    let mut it = argv.iter();
    while let Some(left) = it.next() {
        if left == "--by" {
            return it.next().map(String::as_str);
        }
        if let Some(value) = left.strip_prefix("--by=") {
            return Some(value);
        }
    }
    None
}

fn not_ported(view: Option<&str>) -> anyhow::Result<ExitCode> {
    let mut err = std::io::stderr();
    let shown = view.map_or_else(
        || "undefined".to_owned(),
        |name| serde_json::Value::from(name).to_string(),
    );
    writeln!(err, "ob-history: view {shown} is not ported")?;
    Ok(ExitCode::from(NOT_PORTED))
}

fn run(args: Args) -> anyhow::Result<ExitCode> {
    let options = Options {
        by: args.by,
        ws: args.ws,
        hours: args.hours,
        json: args.json,
        idle: args.idle,
        tool: args.tool,
        slower_than: args.slower_than,
        larger_than: args.larger_than,
        group: args.group,
        workflow: args.workflow,
        job: args.job,
        armada: args.armada,
        flags: views::Flags {
            failed: args.calls.failed,
            retried: args.calls.retried,
        },
    };
    let Some(meta) = meta_dir(args.meta) else {
        anyhow::bail!("no meta directory: set OVERBRIDGE_ROOT or pass --meta");
    };
    if options
        .hours
        .is_some_and(|head| head.is_nan() || head <= 0.0)
    {
        anyhow::bail!("--hours takes a positive number");
    }
    let plan = views::plan(&options)?;
    if let Some(ws) = options.ws.as_deref()
        && !ob_history::store::workspaces(&meta.join("history"))
            .iter()
            .any(|weight| weight == ws)
    {
        anyhow::bail!("no history for {ws}");
    }
    let now = args.now_ms.unwrap_or_else(now_ms);
    if options.by.as_deref() == Some("hooks") && !options.idle {
        let since = options
            .hours
            .map_or(0.0, |head| ob_time::span::hours_before(now, head));
        let text = ob_history::hooks::report(
            &ob_history::store::Files(&meta),
            options.ws.as_deref(),
            since,
            options.json,
        )?;
        writeln!(std::io::stdout(), "{text}")?;
        return Ok(ExitCode::SUCCESS);
    }
    if options.by.as_deref() == Some("lsp") && !options.idle {
        let since = options
            .hours
            .map_or(0.0, |head| ob_time::span::hours_before(now, head));
        let text = ob_history::lsp::report(
            &meta,
            &ob_history::store::Files(&meta),
            options.ws.as_deref(),
            (since, now),
            options.json,
        )?;
        writeln!(std::io::stdout(), "{text}")?;
        return Ok(ExitCode::SUCCESS);
    }
    let deps = match args.deps {
        Some(path) => Some(serde_json::from_str::<ob_history::deps::Deps>(
            &std::fs::read_to_string(path)?,
        )?),
        None => None,
    };
    let env = Env {
        meta: &meta,
        logs: &ob_history::store::Files(&meta),
        now,
        prices: deps.as_ref().and_then(|data| data.prices.as_ref()),
        max_parallel: deps.as_ref().and_then(|data| data.max_parallel),
        utc_offset_minutes: deps.as_ref().map_or(0.0, |data| data.utc_offset_minutes),
        deps: deps.as_ref(),
    };
    match views::run(&options, &plan, &env)? {
        Ran::NotPorted => not_ported(options.by.as_deref()),
        Ran::Printed(point) => {
            write!(std::io::stderr(), "{}", point.err)?;
            write!(std::io::stdout(), "{}", point.out)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// `ob-history perf --meta <dir> --deps <file> --out <file> [--now-ms <n>]`.
fn run_perf(argv: &[String]) -> anyhow::Result<ExitCode> {
    #[derive(Debug, Parser)]
    struct PerfArgs {
        #[arg(long)]
        meta: PathBuf,
        #[arg(long)]
        deps: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        now_ms: Option<f64>,
    }
    let parsed = PerfArgs::parse_from(
        std::iter::once("ob-history perf".to_owned()).chain(argv.iter().cloned()),
    );
    ob_history::perf_cmd::run(&ob_history::perf_cmd::Request {
        meta: parsed.meta,
        deps: parsed.deps,
        now_ms: parsed.now_ms.unwrap_or_else(now_ms),
        out: parsed.out,
    })?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> anyhow::Result<ExitCode> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().is_some_and(|left| left == "perf") {
        return run_perf(argv.get(1..).unwrap_or_default());
    }
    let view = requested_view(&argv);
    if !views::ported(view) {
        return not_ported(view);
    }
    run(Args::parse())
}
