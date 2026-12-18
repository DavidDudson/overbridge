//! `ptyd`: the PTY host as a daemon of its own. Sessions it hosts outlive every client, a GUI included.
//!
//! `ptyd [--root <dir>] [--socket <path>] [--idle-exit-secs <n>]`. The root is `OVERBRIDGE_ROOT` or `~/workspaces`; the socket
//! is `<root>/.overbridge/ptyd.sock`; the scrollback each session keeps is `pty.scrollback-kib` of the root `config.yml`.
//! With no session running and no client for `--idle-exit-secs` (default 300; 0 never) it exits.

use std::io;
use std::num::ParseIntError;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ob_pty::daemon::{Idle, bind, run, take_lock};
use ob_pty::settings::load_scrollback;
use ob_pty::{Host, NativePty};

const DEFAULT_IDLE_SECS: u64 = 300;
/// How often the idle watch wakes: a daemon with sessions open sleeps through almost all of it.
const IDLE_CHECK: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error("{0}")]
    Usage(String),
    #[error("not a number of seconds: {0}")]
    Seconds(#[from] ParseIntError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

struct Args {
    root: PathBuf,
    socket: Option<PathBuf>,
    idle_exit: Duration,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, Failure> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let env_root = std::env::var_os("OVERBRIDGE_ROOT");
    let mut parsed = Args {
        root: ob_fs::resolve_root(env_root.as_deref(), &home),
        socket: None,
        idle_exit: Duration::from_secs(DEFAULT_IDLE_SECS),
    };
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| Failure::Usage(format!("{flag} needs a value")))?;
        match flag.as_str() {
            "--root" => parsed.root = PathBuf::from(value),
            "--socket" => parsed.socket = Some(PathBuf::from(value)),
            "--idle-exit-secs" => parsed.idle_exit = Duration::from_secs(value.parse()?),
            other => return Err(Failure::Usage(format!("unknown flag {other}"))),
        }
    }

    Ok(parsed)
}

fn main() -> Result<(), Failure> {
    let args = parse(std::env::args().skip(1))?;
    let sock = args
        .socket
        .unwrap_or_else(|| args.root.join(".overbridge").join("ptyd.sock"));
    if let Some(dir) = sock.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let Some(_lock) = take_lock(&sock)? else {
        // a live daemon already serves this socket: the start is a no-op
        return Ok(());
    };
    let listener = bind(&sock)?;
    let host = Arc::new(Host::new(Box::new(NativePty), load_scrollback(&args.root)));
    let idle = Idle {
        check: IDLE_CHECK,
        exit_after: if args.idle_exit.is_zero() {
            Duration::MAX
        } else {
            args.idle_exit
        },
    };

    run(&listener, &sock, &host, idle)?;

    Ok(())
}
