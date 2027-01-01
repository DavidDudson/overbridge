//! `obd serve`: run the daemon. A second start while one lives exits 0, like `overbridge serve`.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod log_file;

// glibc keeps freed arena pages resident after a large rebuild; jemalloc gives them back. It has to sit in the binary.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

use std::process::ExitCode;
use std::time::SystemTime;

use clap::{Parser, Subcommand};
use ob_fs::liveness::pid_alive;
use ob_machine::pass;
use obd::daemon::{Config, Daemon, UpstreamConfig};
use obd::ticker::SUPPORTED;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::fmt::writer::MakeWriterExt as _;

#[derive(Debug, Parser)]
#[command(name = "obd", version, about = "overbridge server")]
struct Cli {
    /// Names the socket and pid file (`<stem>.sock`, `<stem>.pid`).
    #[arg(long, default_value = "obd")]
    stem: String,
    /// Front the TS server with files `<stem>.sock` and `<stem>.pid`. Send it every route obd does not answer.
    #[arg(long)]
    upstream_stem: Option<String>,
    /// One argv element of the command that restarts the upstream when it is down. Repeat for each element.
    #[arg(long = "upstream-arg", allow_hyphen_values = true)]
    upstream_start: Vec<String>,
    /// A pass obd runs itself instead of the TS server's `pass-tick` child (repeatable). `reclaim` has no pause rung: it never pauses or thaws a workspace.
    #[arg(long = "own-pass", global = true)]
    own_passes: Vec<String>,
    /// One argv element of the command that starts `overbridge` (repeatable). If given, obd runs the watch tick.
    #[arg(long = "watch-arg", allow_hyphen_values = true)]
    watch_arg: Vec<String>,
    /// One argv element of the command that runs an action's words, such as `overbridge` (repeatable). If given, obd serves `POST /v1/action`.
    #[arg(long = "action-arg", allow_hyphen_values = true)]
    action_arg: Vec<String>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Serve on the socket until replaced, stopped or idle (the default).
    Serve,
    /// Hold one agent's terminal apart from obd, so it outlives an obd restart. obd starts this.
    Hold {
        #[arg(long)]
        dir: std::path::PathBuf,
        #[arg(long)]
        stem: String,
        #[arg(long)]
        rows: u16,
        #[arg(long)]
        cols: u16,
        #[arg(long)]
        scrollback: usize,
    },
}

/// The passes named on the command line; one obd cannot run yet is an error, so a typo never silently drops a pass.
fn own_passes(names: &[String]) -> anyhow::Result<Vec<pass::Name>> {
    let mut out = Vec::new();
    for name in names {
        let pass = pass::Name::parse(name)
            .filter(|item| SUPPORTED.contains(item))
            .ok_or_else(|| anyhow::anyhow!("the server cannot run the {name} pass yet"))?;
        if !out.contains(&pass) {
            out.push(pass);
        }
    }
    Ok(out)
}

/// Lets obd tell a holder left over from before an upgrade; a failed write only leaves its build unknown.
fn record_holder_build(dir: &std::path::Path, stem: &str) {
    let env = |name: &str| std::env::var(name).ok();
    let id = obd::version::resolve_id(
        env("OVERBRIDGE_VERSION").as_deref(),
        env("OVERBRIDGE_BUILD_TIME").as_deref(),
    );
    let record = serde_json::json!({
        "pid": std::process::id(),
        "version": id.version,
        "buildTime": id.build_time,
    });
    if let Err(err) = std::fs::write(ob_pty::holder::version_path(dir, stem), record.to_string()) {
        tracing::warn!(error = %err, "could not record the holder's build");
    }
}

/// `obd hold`: keep one agent's terminal until it ends; none for any other command.
fn run_hold(cli: &Cli) -> Option<ExitCode> {
    let Some(Cmd::Hold {
        dir,
        stem,
        rows,
        cols,
        scrollback,
    }) = &cli.command
    else {
        return None;
    };

    record_holder_build(dir, stem);

    Some(
        match ob_pty::holder::hold(
            &ob_pty::NativePty,
            &ob_pty::holder::Holding {
                dir,
                stem,
                size: ob_pty::Size {
                    rows: *rows,
                    cols: *cols,
                },
                scrollback: *scrollback,
                linger: ob_pty::holder::LINGER,
            },
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                tracing::warn!(error = %err, "the holder ended");
                ExitCode::FAILURE
            }
        },
    )
}

/// Agents run in holders when this executable's path can be read, else inside the daemon.
fn session_handle(root: &std::path::Path) -> obd::session_run::SessionHandle {
    std::env::current_exe().map_or_else(
        |_| {
            obd::session_run::SessionHandle::native_with(ob_pty::settings::load_scrollback(
                root,
                obd::providers::PROVIDERS.vocabulary(),
            ))
        },
        |exe| {
            obd::session_run::SessionHandle::holding(
                &obd::files::meta_dir(root),
                ob_pty::settings::load_scrollback(root, obd::providers::PROVIDERS.vocabulary()),
                exe,
            )
        },
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    if let Some(code) = run_hold(&cli) {
        return Ok(code);
    }

    let mut cfg = Config::from_env(
        |key| std::env::var(key).ok(),
        &cli.stem,
        std::process::id(),
        rustix::process::getuid().as_raw(),
        &std::env::temp_dir(),
    );

    // the daemon starts with no stderr: its log file is the only place its passes, sweep and watch can be read
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .with_ansi(false)
        .with_writer(std::io::stderr.and(log_file::LogFile::new(
            &obd::files::meta_dir(&cfg.root).join("logs"),
            cfg.pid,
            &cfg.id.version,
        )))
        .init();

    ob_meter::gh::init("obd", &obd::files::meta_dir(&cfg.root));

    // an upgrade replaces the binary's path, so its absence says this daemon is old
    cfg.worker_file = std::env::current_exe().ok();
    cfg.passes = own_passes(&cli.own_passes)?;
    cfg.watch = (!cli.watch_arg.is_empty()).then_some(cli.watch_arg);
    cfg.upstream = cli.upstream_stem.map(|stem| UpstreamConfig {
        stem,
        start: cli.upstream_start,
    });

    let Some(daemon) = Daemon::start(&cfg, pid_alive, SystemTime::now())? else {
        tracing::info!("already running");
        return Ok(ExitCode::SUCCESS);
    };
    tracing::info!(sock = %cfg.sock().display(), "serving");
    let old_panes = tokio::spawn(obd::tmux_run::stop_old(obd::files::meta_dir(&cfg.root)));

    let sessions = session_handle(&cfg.root);
    let sessions = sessions.with_rebuild(obd::rebuilder(&cfg.root));
    // listed before the socket answers, so no request can start an agent beside one a holder still runs
    let held = sessions.begin_restore();
    daemon.core().set_sessions(sessions);
    if !cli.action_arg.is_empty() {
        daemon
            .core()
            .set_actions(action_host(&daemon.core(), &cfg.root, cli.action_arg));
    }
    tokio::spawn(restore_sessions(
        daemon.core(),
        held,
        obd::files::meta_dir(&cfg.root).join(ob_pty::SOCKET_NAME),
    ));
    install_lsp(&daemon.core(), &cfg);
    install_diffs(&daemon.core(), &cfg);
    install_gui_chat(&daemon.core(), &cfg);
    let gui_watch = watch_gui(daemon.core(), obd::files::meta_dir(&cfg.root));
    let _spawns_watch = obd::spawns_run::start(obd::files::meta_dir(&cfg.root));
    let apps_watch = obd::apps_watch::start(cfg.root.clone(), daemon.core());
    // its own task: retrying a busy port must not delay serving
    let receiver = {
        let (cfg, core) = (cfg.clone(), daemon.core());
        tokio::spawn(async move { obd::webhook_run::start_for(&cfg, core).await })
    };
    // after the socket is serving: reading the token spawns `gh`, and the route stays with the
    // upstream until this is done
    tokio::spawn(obd::prlist_run::install(cfg.clone(), daemon.core()));
    tokio::spawn(expire_rules_forever(cfg.root.clone()));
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

    if !receiver.is_finished() {
        receiver.abort();
    } else if let Ok(Some(receiver)) = receiver.await {
        receiver.stop();
    }
    apps_watch.abort();
    drop(gui_watch);
    // a shutdown inside the grace must still send the kill
    drop(old_panes.await);
    Ok(ExitCode::SUCCESS)
}

/// Take over the held agents behind the serving socket, telling the frontends each step, then serve the session wire.
async fn restore_sessions(
    core: std::sync::Arc<obd::handler::Core>,
    held: Vec<ob_pty::holder::Listed>,
    wire: std::path::PathBuf,
) {
    let Some(sessions) = core.sessions().cloned() else {
        return;
    };
    let (handle, events) = (sessions.clone(), std::sync::Arc::clone(&core));
    let restored = tokio::task::spawn_blocking(move || {
        handle.restore_held(&held, || {
            events.events().publish("sidebar");
        })
    })
    .await;
    let taken = match restored {
        Ok(taken) => taken,
        // the take-over stays open, so no request can start a second agent beside a held one
        Err(error) => {
            tracing::error!(%error, "the take-over failed; restart obd to retry it");
            return;
        }
    };
    if taken > 0 {
        tracing::info!(taken, "took over agents a previous obd left running");
    }
    if let Err(err) = sessions.serve_wire(&wire) {
        tracing::warn!(error = %err, "the session socket is not served; GUI terminals cannot attach");
    }
}

/// Host language servers when the root config turns `lsp.enabled` on. A section that does not load leaves them off.
/// The action host, which also serves human decisions when its token file can be made.
fn action_host(
    core: &std::sync::Arc<obd::handler::Core>,
    root: &std::path::Path,
    base: Vec<String>,
) -> obd::action_run::ActionHandle {
    let meta = obd::files::meta_dir(root);
    let runner = obd::action_run::command_runner(base.clone());
    let runner = obd::action_run::with_ship_requests(meta.clone(), runner);
    let runner = obd::action_run::with_inbox_retries(meta.clone(), runner);
    let runner = obd::action_run::with_finding_decisions(meta.clone(), runner);
    let runner = obd::action_run::with_binding_runs(root.to_path_buf(), base, runner);
    let stopper = obd::session_run::agent_stopper(std::sync::Arc::clone(core));
    let runner = obd::action_run::with_agent_stops(stopper, runner);
    let writer = obd::pr_threads_run::writer(std::sync::Arc::clone(core));
    let runner = obd::action_run::with_thread_writes(writer, runner);
    let runner = obd::settings_run::with_settings_saves(root.to_path_buf(), runner);
    let host = obd::action_run::ActionHandle::new(runner)
        .with_ledger_file(meta.join(ob_action::LEDGER_FILE));
    let path = meta.join(ob_action::HUMAN_TOKEN_FILE);

    match obd::action_run::ensure_token(&path) {
        Ok(()) => host.with_human(obd::action_run::token_verifier(path)),
        Err(_) => host,
    }
}

/// Answer `GET /view/diff/<ws>`.
fn install_diffs(core: &std::sync::Arc<obd::handler::Core>, cfg: &Config) {
    let handle =
        obd::diff_run::DiffHandle::new(cfg.root.clone()).with_lists(core.prlists().clone());
    core.set_diffs(handle);
}

/// Follows the GUI's files; a `labels` change first drops the caches of workspaces that left.
fn watch_gui(
    core: std::sync::Arc<obd::handler::Core>,
    meta: std::path::PathBuf,
) -> obd::gui_watch::GuiWatch {
    core.tops().follow_state(&meta);

    obd::gui_watch::start(
        &meta.clone(),
        std::sync::Arc::new(move |key: &str| {
            if key == "labels" {
                core.tops().follow_state(&meta);
            }
            core.events().publish(key);
        }),
    )
}

fn install_gui_chat(core: &std::sync::Arc<obd::handler::Core>, cfg: &Config) {
    install_thread(core, cfg);
    install_chat(core, cfg);
}

/// Answer `/chat/*`, only while `gui-chat.sessions`.
fn install_chat(core: &std::sync::Arc<obd::handler::Core>, cfg: &Config) {
    if !obd::chat_route::enabled(&cfg.root) {
        return;
    }
    let path = obd::files::meta_dir(&cfg.root).join(ob_action::HUMAN_TOKEN_FILE);
    if let Err(error) = obd::action_run::ensure_token(&path) {
        tracing::warn!(error = %error, "no human token, so no chat sessions");
        return;
    }
    let events = std::sync::Arc::clone(core);
    core.set_chat(obd::chat_route::host(
        &cfg.root,
        obd::action_run::token_verifier(path),
        std::sync::Arc::new(move |key: &str| {
            events.events().publish(key);
        }),
    ));
}

fn install_thread(core: &std::sync::Arc<obd::handler::Core>, cfg: &Config) {
    if !obd::thread_run::enabled(&cfg.root) {
        return;
    }
    let events = std::sync::Arc::clone(core);
    tokio::spawn(obd::thread_run::watch(
        cfg.root.clone(),
        move |key: &str| {
            events.events().publish(key);
        },
    ));
}

fn install_lsp(core: &std::sync::Arc<obd::handler::Core>, cfg: &Config) {
    let Ok(layers) = ob_config::load_root_layers(
        &cfg.root.join("config.yml"),
        obd::providers::PROVIDERS.vocabulary(),
    ) else {
        return;
    };
    let section = match ob_lsp::config::LspSection::from_config(
        layers.to_json(),
        obd::providers::PROVIDERS,
    ) {
        Ok(section) if section.enabled => section,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(%error, "lsp config refused, language servers stay off");
            return;
        }
    };
    let handle =
        obd::lsp_run::LspHandle::new(section, cfg.root.clone(), obd::files::meta_dir(&cfg.root));
    core.set_lsp(handle.clone());
    tokio::spawn(sweep_forever(handle));
}

const EXPIRE_RULES_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Reject the rule proposals that can no longer apply, whether or not a window is open.
async fn expire_rules_forever(root: std::path::PathBuf) {
    let mut tick = tokio::time::interval(EXPIRE_RULES_EVERY);
    loop {
        tick.tick().await;
        let root = root.clone();
        let pass = tokio::task::spawn_blocking(move || {
            obd::expire_rules(&root, &obd::files::meta_dir(&root));
        });
        if let Err(error) = pass.await {
            tracing::warn!(%error, "could not check the rule proposals");
        }
    }
}

/// Stop idle, oversized and dead language servers on a timer.
async fn sweep_forever(handle: obd::lsp_run::LspHandle) {
    let mut tick = tokio::time::interval(obd::lsp_run::SWEEP_EVERY);
    loop {
        tick.tick().await;
        let sweeper = handle.clone();
        let Ok(events) = tokio::task::spawn_blocking(move || sweeper.sweep()).await else {
            continue;
        };
        for event in events {
            tracing::info!(lang = %event.key.lang, root = %event.key.root.display(), kind = ?event.kind, "lsp server stopped");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_passes_accepts_only_what_obd_can_run_and_collapses_repeats() {
        let names = |value: &[&str]| {
            value
                .iter()
                .map(|text| (*text).to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(own_passes(&names(&[])).unwrap(), []);
        assert_eq!(
            own_passes(&names(&["usage", "usage"])).unwrap(),
            [pass::Name::Usage]
        );
        assert_eq!(
            own_passes(&names(&["export", "usage"])).unwrap(),
            [pass::Name::Export, pass::Name::Usage]
        );
        assert_eq!(
            own_passes(&names(&["priority", "reap", "reclaim", "usage"])).unwrap(),
            [
                pass::Name::Priority,
                pass::Name::Reap,
                pass::Name::Reclaim,
                pass::Name::Usage
            ]
        );
        let err = own_passes(&names(&["nap"])).unwrap_err().to_string();
        assert_eq!(err, "the server cannot run the nap pass yet");
    }
}
