//! What `go` and `next` move: the window.

use ob_fs::gui_focus;

use crate::Ctx;
use crate::failure::Failure;

/// The workspace the open window shows, if any.
pub(crate) fn shown(ctx: &Ctx<'_>) -> Result<Option<String>, Failure> {
    gui_focus::shown(&ctx.env.meta()).ok_or_else(|| Failure::say("no GUI is open"))
}

pub(crate) fn ask(ctx: &Ctx<'_>, ws: &str) -> Result<(), Failure> {
    gui_focus::ask(&ctx.env.meta(), ws, ctx.now_ms)
        .map_err(|fault| Failure::say(format!("could not move the window: {fault}")))
}
