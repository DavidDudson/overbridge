//! The session host `just gui-bench` gives its terminal panes: every session runs the same program, which fills the
//! scrollback, asks for a blinking cursor and then waits. Its output is read in batches, so no client falls
//! far enough behind to be dropped. Run: `session_host <socket>`.

use std::error::Error;
use std::io::{self, BufRead, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ob_pty::daemon::{self, Idle};
use ob_pty::{Backend, Failure, Host, NativePty, Size, Spawn, Spawned};

/// Long enough for the program to fill the terminal's buffer between reads.
const BATCH: Duration = Duration::from_millis(5);

/// Replaces the program and folder a client asks for, so no figure follows the user's shell or folders.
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

        let spawned = NativePty.spawn(&spec, size)?;

        Ok(Spawned {
            reader: Box::new(Batched(spawned.reader)),
            ..spawned
        })
    }
}

/// Waits before each read, so the terminal's many small writes reach a client as a few chunks.
struct Batched(Box<dyn BufRead + Send>);

impl Read for Batched {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl BufRead for Batched {
    #[expect(
        clippy::disallowed_methods,
        reason = "the pause is what batches the reads; no event says the program is done writing"
    )]
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        thread::sleep(BATCH);
        self.0.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.0.consume(amount);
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
