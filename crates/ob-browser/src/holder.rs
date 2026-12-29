//! A holder run inside the process that wants to watch: it starts the browser and serves it from a thread.

use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use crate::child::ChildProcess;
use crate::driver::{Process as _, ProcessError};
use crate::hold::{Hub, bind, serve};

/// Dropping it ends the browser, for every client, and removes the socket.
#[derive(Debug)]
pub struct Holder {
    process: ChildProcess,
    pid: u32,
    hub: Hub,
    relay: Option<JoinHandle<()>>,
    socket: PathBuf,
}

impl Holder {
    /// Listens on `socket` before returning, so a client can connect at once. Call it only when nothing answers there.
    ///
    /// # Errors
    ///
    /// The socket could not be made or the browser did not start with its debugging pipe.
    pub fn start(
        socket: &Path,
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    ) -> Result<Self, ProcessError> {
        let listener =
            bind(socket).map_err(|error| ProcessError(format!("{}: {error}", socket.display())))?;
        let mut process = ChildProcess::new(program, args, env);
        let (pid, input, output) = process.launch_piped()?;
        let hub = Hub::new(pid);
        let shared = hub.clone();
        let relay = thread::spawn(move || serve(&listener, output, input, &shared));

        Ok(Self {
            process,
            pid,
            hub,
            relay: Some(relay),
            socket: socket.to_path_buf(),
        })
    }

    #[must_use]
    pub fn agent_attached(&self) -> bool {
        self.hub.agent_attached()
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.process.terminate(self.pid);

        // the relay wakes itself through the socket, so the file goes after it
        if let Some(relay) = self.relay.take() {
            relay.join().unwrap_or_default();
        }

        std::fs::remove_file(&self.socket).unwrap_or_default();
    }
}
