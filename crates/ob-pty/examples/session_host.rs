//! The session host `just gui-bench` gives its terminal panes: every session runs the same program, which fills the
//! scrollback, asks for a blinking cursor and then waits. Run: `session_host <socket>`.

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ob_pty::daemon::{self, Idle};
use ob_pty::{Backend, Failure, Host, NativePty, Size, Spawn, Spawned};

/// Whatever a client asks for is replaced, so no figure follows the user's shell or folders.
struct Fixed;

impl Backend for Fixed {
    fn spawn(&self, spec: &Spawn, size: Size) -> Result<Spawned, Failure> {
        let spec = Spawn {
            argv: ["sh", "-c", "printf '\\033[1 q'; seq 1 5000; exec cat"]
                .map(str::to_owned)
                .into(),
            env: spec.env.clone(),
            cwd: "/".into(),
        };

        NativePty.spawn(&spec, size)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let sock = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("usage: session_host <socket>")?,
    );
    if let Some(folder) = sock.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let listener = daemon::bind(&sock)?;
    let host = Arc::new(Host::new(Box::new(Fixed), 256 * 1024));
    let never = Idle {
        check: Duration::from_secs(3600),
        exit_after: Duration::MAX,
    };
    daemon::run(&listener, &sock, &host, never)?;

    Ok(())
}
