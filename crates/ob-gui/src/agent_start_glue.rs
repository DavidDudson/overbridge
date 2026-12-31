//! "Start agent" in the shell: gathers what `agent_start.rs` needs and attaches the pane it starts.

use std::time::Duration;

use gpui::Context;
use ob_terminal_gpui::{PaneKind, session_id};

use super::Shell;
use crate::agent_attach;

/// A workspace's first launch can take the server this long.
const LIMIT: Duration = Duration::from_secs(35);

pub(super) fn start(shell: &mut Shell, ws: &str, cx: &mut Context<'_, Shell>) {
    let Some(daemon) = shell
        .reach
        .daemon
        .as_ref()
        .map(|daemon| daemon.within(LIMIT))
    else {
        return;
    };
    if !shell.panes.starts.begin(ws) {
        return;
    }
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let asked = ws.clone();
        let answer = cx
            .background_executor()
            .spawn(async move { agent_attach::resume(&daemon, &asked) })
            .await;
        this.update(cx, |shell, cx| {
            if shell.panes.starts.finish(&ws, answer.map(drop)) {
                shell
                    .panes
                    .terminals
                    .close(&session_id(&ws, PaneKind::Claude));
                shell.panes.terminals.ensure(&ws, PaneKind::Claude, cx);
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
    cx.notify();
}
