//! `overbridge tab <name> [--prompt text]`: bring a workspace's tab to the front, opening it when it has none .
//!
//! An iceboxed workspace is thawed instead (`thaw.rs`).

use ob_mux::TabFocus;
use ob_ws::LaunchRole;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::layout::tab_spec;
use crate::opening::{Opening, log, require_tab, sidebar_pane, verify_agent};
use crate::order::is_removing;
use crate::state::{read_workspace, require_ws};
use crate::thaw::thaw;

const USAGE: &str = "usage: overbridge tab <name> [--prompt text]";

/// `overbridge tab`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["prompt"], &[])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;

    show_tab(
        ctx,
        &ws,
        parsed.value("prompt").filter(|text| !text.is_empty()),
        None,
    )
}

/// Bring `ws`'s tab to the front, opening it with `prompt` (else `default_prompt`) when it has none.
/// An open tab already has its agent, so only an explicit `prompt` is reported as not sent.
pub(crate) fn show_tab(
    ctx: &mut Ctx<'_>,
    ws: &str,
    prompt: Option<&str>,
    default_prompt: Option<&str>,
) -> Result<(), Failure> {
    let record = read_workspace(ctx, ws)?;

    if is_removing(&record, ctx.now_ms) {
        return Err(Failure::say(format!(
            "{ws} is being removed, so it gets no tab. Once it is gone its claims are free"
        )));
    }
    if record.contains_key("iceboxed") {
        return thaw(ctx, ws, &record, prompt);
    }

    if ctx.mux.in_session() && ctx.mux.tabs().contains(&ws.to_owned()) {
        let pane = sidebar_pane(ctx, ws);
        // switching to the tab that already has focus can fail, so the result is ignored
        drop(ctx.mux.go_to_tab(ws, pane.as_deref()));

        if prompt.is_some_and(|text| !text.is_empty()) {
            log(ctx, &format!("{ws} already has a tab. Prompt not sent"));
        }

        return Ok(());
    }
    let first = prompt.or(default_prompt);
    let opening = Opening {
        ws,
        record: &record,
        prompt: first,
        resume: false,
        focus: TabFocus::Foreground,
        role: LaunchRole::Implementer,
    };

    require_tab(ctx, &opening)?;
    let cwd = tab_spec(ctx, ws, &record, (LaunchRole::Implementer, first), false)?
        .main
        .cwd;

    verify_agent(ctx, ws, &cwd, first)
}
