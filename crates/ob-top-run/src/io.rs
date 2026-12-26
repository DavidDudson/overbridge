use std::io::Write;
use std::path::PathBuf;

use ob_mux::Mux;
use ob_top_cmd::{Host, POLL_MS, TopPane};

use crate::host::{Remove, Serve};
use crate::wake;

pub struct RunIo<'a> {
    pub mux: &'a dyn Mux,
    /// Runs `overbridge`, for the children a press starts.
    pub own: Vec<String>,
    pub events: Option<PathBuf>,
    pub serve: Serve,
    pub remove: Remove<'a>,
    pub cleanable: &'a dyn Fn(&str) -> bool,
    pub sample: &'a dyn Fn() -> Option<serde_json::Value>,
    pub tops: &'a dyn Fn(&str) -> Option<serde_json::Value>,
    pub kept: &'a dyn Fn(&str) -> Option<String>,
    pub prs: &'a dyn Fn(&[String]) -> Vec<ob_proto::gui::TopMenuPr>,
    /// Stdin and stdout are a terminal.
    pub terminal: bool,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for RunIo<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RunIo").finish_non_exhaustive()
    }
}

/// Runs the pane until it closes. The change stream wakes it between timer ticks.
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
