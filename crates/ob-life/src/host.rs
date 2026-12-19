//! The multiplexer a command types into: the tmux session `$OVERBRIDGE_SESSION` names, else `workspaces` (`sessionName`).

use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};

/// The tmux session `$OVERBRIDGE_SESSION` names, else `workspaces`.
#[must_use]
pub(crate) fn session_name(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned())
}

/// The tmux client for the process whose variables `var` reads; `conf` is the server config a new session starts with.
#[must_use]
pub fn tmux(
    var: &dyn Fn(&str) -> Option<String>,
    conf: Option<&std::path::Path>,
) -> Client<System> {
    let session = session_name(var);

    Client::new(
        System::default(),
        Options {
            session,
            in_session: var("TMUX").is_some_and(|value| !value.is_empty()),
            own_pane: var("TMUX_PANE"),
            conf: conf.map(|path| path.to_string_lossy().into_owned()),
        },
    )
}
