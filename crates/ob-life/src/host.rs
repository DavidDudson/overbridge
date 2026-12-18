//! The multiplexer a command types into: the tmux session `$OVERBRIDGE_SESSION` names, else `workspaces` (`sessionName`).

use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};

/// The tmux session `$OVERBRIDGE_SESSION` names; a pre-rename `WS_SESSION` still does; else `workspaces`.
#[must_use]
pub(crate) fn session_name(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SESSION")
        .or_else(|| var("WS_SESSION"))
        .unwrap_or_else(|| "workspaces".to_owned())
}

/// The tmux client for the process whose variables `var` reads. A pre-rename `WS_SESSION` still names the session.
#[must_use]
pub fn tmux(var: &dyn Fn(&str) -> Option<String>) -> Client<System> {
    let session = session_name(var);

    Client::new(
        System::default(),
        Options {
            session,
            in_session: var("TMUX").is_some(),
            own_pane: var("TMUX_PANE"),
            conf: None,
        },
    )
}
