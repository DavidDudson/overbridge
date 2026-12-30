//! A holder run inside the process that wants to watch: it starts the browser and serves it from a thread.

use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use crate::child::ChildProcess;
use crate::driver::{Process as _, ProcessError};
use crate::hold::{Hub, bind, serve};

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("{}: {source}", path.display())]
    Socket {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Launch(#[from] ProcessError),
}

/// Dropping it ends the browser, for every client, and removes the socket.
#[derive(Debug)]
pub struct Holder {
    process: ChildProcess,
    pid: u32,
    hub: Hub,
    relay: Option<JoinHandle<()>>,
    socket: PathBuf,
    inode: Option<u64>,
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
    ) -> Result<Self, StartError> {
        let listener = bind(socket).map_err(|source| StartError::Socket {
            path: socket.to_path_buf(),
            source,
        })?;
        let inode = inode_of(socket);
        let mut process = ChildProcess::new(program, args, env);
        let (pid, input, output) = process.launch_piped()?;
        let hub = Hub::new(pid).remembering(socket.with_extension("stop"));
        let shared = hub.clone();
        let relay = thread::spawn(move || serve(&listener, output, input, &shared));

        Ok(Self {
            process,
            pid,
            hub,
            relay: Some(relay),
            socket: socket.to_path_buf(),
            inode,
        })
    }

    #[must_use]
    pub fn agent_attached(&self) -> bool {
        self.hub.agent_attached()
    }

    /// Takes the socket away, unless another holder has bound there since, so nothing new connects.
    pub fn unlist(&self) {
        if self.inode.is_some() && inode_of(&self.socket) == self.inode {
            std::fs::remove_file(&self.socket).unwrap_or_default();
        }
    }
}

fn inode_of(socket: &Path) -> Option<u64> {
    std::fs::symlink_metadata(socket)
        .ok()
        .map(|found| found.ino())
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.unlist();
        self.process.terminate(self.pid);

        if let Some(relay) = self.relay.take() {
            relay.join().unwrap_or_default();
        }
    }
}
