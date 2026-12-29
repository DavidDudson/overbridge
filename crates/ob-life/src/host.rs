//! The multiplexer a command drives: the tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.

use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};

/// The tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.
#[must_use]
pub(crate) fn session_name(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned())
}

/// The tmux client for the process whose variables `var` reads. No command looks for a session.
///
/// `conf` is the server config a new session starts with.
#[must_use]
pub fn tmux(
    var: &dyn Fn(&str) -> Option<String>,
    conf: Option<&std::path::Path>,
) -> Client<System> {
    Client::new(
        System::default(),
        Options {
            session: session_name(var),
            in_session: false,
            own_pane: var("TMUX_PANE"),
            conf: conf.map(|path| path.to_string_lossy().into_owned()),
        },
    )
}
