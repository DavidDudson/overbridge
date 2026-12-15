//! `ob-history`: `overbridge history` over the history files, for the views folded natively.
//!
//! Exit 3 means "not ported": the caller runs the TypeScript command instead.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;

/// Exit code for a view this binary does not fold.
const NOT_PORTED: u8 = 3;

#[derive(Debug, Parser)]
#[command(name = "ob-history", about = "Fold the overbridge history files")]
struct Args {
    /// Which view; the default summary is not ported yet.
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
    /// The meta directory; default `<OVERBRIDGE_ROOT or ~/workspaces>/.overbridge`.
    #[arg(long)]
    meta: Option<PathBuf>,
    /// The current time in epoch ms, for tests.
    #[arg(long)]
    now_ms: Option<f64>,
}

fn meta_dir(arg: Option<PathBuf>) -> Option<PathBuf> {
    arg.or_else(|| {
        let root = std::env::var_os("OVERBRIDGE_ROOT")
            .or_else(|| std::env::var_os("WS_ROOT"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("workspaces")))?;
        Some(root.join(".overbridge"))
    })
}

fn now_ms() -> f64 {
    #[allow(
        clippy::cast_precision_loss,
        reason = "epoch milliseconds fit a double exactly until the year 287396"
    )]
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// The value of `--by` in a raw argument list, read before clap so flags of an unported view cannot fail the parse.
fn requested_view(argv: &[String]) -> Option<&str> {
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        if a == "--by" {
            return it.next().map(String::as_str);
        }
        if let Some(v) = a.strip_prefix("--by=") {
            return Some(v);
        }
    }
    None
}

fn not_ported(view: Option<&str>) -> anyhow::Result<ExitCode> {
    let mut err = std::io::stderr();
    writeln!(err, "ob-history: view {view:?} is not ported")?;
    Ok(ExitCode::from(NOT_PORTED))
}

fn run(args: Args) -> anyhow::Result<ExitCode> {
    if args.by.as_deref() != Some("hooks") {
        return not_ported(args.by.as_deref());
    }
    let Some(meta) = meta_dir(args.meta) else {
        anyhow::bail!("no meta directory: set OVERBRIDGE_ROOT or pass --meta");
    };
    if args.hours.is_some_and(|h| h.is_nan() || h <= 0.0) {
        anyhow::bail!("--hours takes a positive number");
    }
    if let Some(ws) = args.ws.as_deref()
        && !ob_history::store::workspaces(&meta.join("history"))
            .iter()
            .any(|w| w == ws)
    {
        anyhow::bail!("no history for {ws}");
    }
    let since = args.hours.map_or(0.0, |h| {
        (-h).mul_add(3_600_000.0, args.now_ms.unwrap_or_else(now_ms))
    });
    let text = ob_history::hooks::report(&meta, args.ws.as_deref(), since, args.json)?;
    writeln!(std::io::stdout(), "{text}")?;
    Ok(ExitCode::SUCCESS)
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
    if argv.first().is_some_and(|a| a == "perf") {
        return run_perf(argv.get(1..).unwrap_or_default());
    }
    let view = requested_view(&argv);
    if view.is_some_and(|v| v != "hooks") {
        return not_ported(view);
    }
    run(Args::parse())
}
