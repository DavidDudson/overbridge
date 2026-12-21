//! What the commands need of the process around them, and the loop that runs a pane in it.

use std::io::Write;
use std::path::PathBuf;

use ob_mux::Mux;
use ob_top_cmd::{Host, POLL_MS, TopPane};

use crate::host::{Remove, Serve};
use crate::wake;

/// What the commands need of the process around them.
pub struct RunIo<'a> {
    pub mux: &'a dyn Mux,
    /// The command that runs `overbridge`, for the children a press starts.
    pub own: Vec<String>,
    /// The server's change stream, when it is on.
    pub events: Option<PathBuf>,
    /// The server's rebuild of a workspace's cache.
    pub serve: Serve,
    /// Begin removing a workspace and leave its tab.
    pub remove: Remove<'a>,
    /// Whether a workspace can be wiped now.
    pub cleanable: &'a dyn Fn(&str) -> bool,
    /// Whether stdin and stdout are a terminal.
    pub terminal: bool,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for RunIo<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RunIo").finish_non_exhaustive()
    }
}

/// Run the pane until it closes; the server's change stream wakes it between its timer's.
pub(crate) fn drive<H: Host>(
    pane: &mut TopPane<H>,
    wake_on: Option<(PathBuf, String)>,
) -> std::io::Result<()> {
    match (wake_on, ob_pane::wakes()) {
        (Some((sock, key)), Ok((notify, wakes))) => {
            wake::start(&notify, sock, key);

            ob_pane::run_woken(pane, POLL_MS, &wakes)
        }
        _ => ob_pane::run(pane, POLL_MS),
    }
}
