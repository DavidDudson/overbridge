//! `obd serve`: run the daemon. A second start while one lives exits 0, like `overbridge serve`.

use std::process::ExitCode;
use std::time::SystemTime;

use clap::{Parser, Subcommand};
use obd::daemon::{Config, Daemon};
use obd::files::pid_alive;
use tokio::signal::unix::{SignalKind, signal};

#[derive(Debug, Parser)]
#[command(name = "obd", version, about = "overbridge daemon")]
struct Cli {
    /// Names the socket and pid file (`<stem>.sock`, `<stem>.pid`).
    #[arg(long, default_value = "obd")]
    stem: String,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Serve on the socket until replaced, stopped or idle (the default).
    Serve,
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let (Some(Cmd::Serve) | None) = cli.command;

    let cfg = Config::from_env(
        |k| std::env::var(k).ok(),
        &cli.stem,
        std::process::id(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
    );

    let Some(daemon) = Daemon::start(&cfg, pid_alive, SystemTime::now())? else {
        tracing::info!("already running");
        return Ok(ExitCode::SUCCESS);
    };
    tracing::info!(sock = %cfg.sock().display(), "serving");

    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    daemon
        .run(async move {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
        })
        .await;
    Ok(ExitCode::SUCCESS)
}
