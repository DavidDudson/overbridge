//! What `go` and `next` move: tmux tabs, or the window when there is no tmux.

use ob_fs::gui_focus;

use crate::Ctx;
use crate::failure::Failure;
use crate::up::headless;

pub(crate) enum Window {
    Tabs,
    /// The window is open, showing the workspace.
    Gui(Option<String>),
}

pub(crate) fn of(ctx: &Ctx<'_>) -> Result<Window, Failure> {
    if ctx.mux.in_session() || headless(ctx).is_none() {
        return Ok(Window::Tabs);
    }

    gui_focus::shown(&ctx.env.meta())
        .map(Window::Gui)
        .ok_or_else(|| Failure::say("no GUI is open"))
}

/// The window has workspaces only, no orchestration tabs.
pub(crate) fn is_workspace(tab: &str) -> bool {
    !tab.starts_with('@')
}

pub(crate) fn ask(ctx: &Ctx<'_>, ws: &str) -> Result<(), Failure> {
    gui_focus::ask(&ctx.env.meta(), ws, ctx.now_ms)
        .map_err(|fault| Failure::say(format!("could not move the window: {fault}")))
}
