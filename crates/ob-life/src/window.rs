//! What `go` and `next` move: tmux tabs, or the window when the terminal is outside tmux.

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
    if ctx.mux.in_session() {
        return Ok(Window::Tabs);
    }
    if let Some(shown) = gui_focus::shown(&ctx.env.meta()) {
        return Ok(Window::Gui(shown));
    }
    if headless(ctx).is_some() {
        return Err(Failure::say("no GUI is open"));
    }

    Ok(Window::Tabs)
}

/// The window has workspaces only, no orchestration tabs.
pub(crate) fn is_workspace(tab: &str) -> bool {
    !tab.starts_with('@')
}

pub(crate) fn ask(ctx: &Ctx<'_>, ws: &str) -> Result<(), Failure> {
    gui_focus::ask(&ctx.env.meta(), ws, ctx.now_ms)
        .map_err(|fault| Failure::say(format!("could not move the window: {fault}")))
}
