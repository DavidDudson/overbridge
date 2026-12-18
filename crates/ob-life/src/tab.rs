//! `overbridge tab <name> [--prompt text]`: bring a workspace's tab to the front, opening it when it has none (`showTab` in
//! `src/start.ts`).
//!
//! An iceboxed workspace is thawed instead (`thaw.rs`).

use ob_mux::TabFocus;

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
    let record = read_workspace(ctx, &ws)?;
    let prompt = parsed.value("prompt").filter(|text| !text.is_empty());

    if is_removing(&record, ctx.now_ms) {
        return Err(Failure::say(format!(
            "{ws} is being removed, so it gets no tab; once it is gone its claims are free"
        )));
    }
    if record.contains_key("iceboxed") {
        return thaw(ctx, &ws, &record, prompt);
    }

    if ctx.mux.in_session() && ctx.mux.tabs().contains(&ws) {
        let pane = sidebar_pane(ctx, &ws);
        // switching to the tab that already has focus can fail, so the result is ignored
        drop(ctx.mux.go_to_tab(&ws, pane.as_deref()));

        if prompt.is_some() {
            log(ctx, &format!("{ws} already has a tab; prompt not sent"));
        }

        return Ok(());
    }

    let opening = Opening {
        ws: &ws,
        record: &record,
        prompt,
        resume: false,
        focus: TabFocus::Foreground,
    };

    require_tab(ctx, &opening)?;
    let cwd = tab_spec(ctx, &ws, &record, prompt, false)?.main.cwd;

    verify_agent(ctx, &ws, &cwd, prompt)
}
