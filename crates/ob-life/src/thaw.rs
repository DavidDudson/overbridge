//! `overbridge thaw <name> [--prompt text]`: bring an iceboxed workspace back (`thaw` in `src/icebox.ts`).
//!
//! A workspace whose worktrees were dropped needs them restored and its files scaffolded again, which this port does not
//! do yet: that is TypeScript's.

use serde_json::{Map, Value};

use ob_mux::TabFocus;
use ob_ws::thaw_first_message;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::opening::{Opening, log, require_tab};
use crate::state::{read_workspace, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge thaw <name> [--prompt text]";

/// Thaw `ws` (whose `record` was just read): leave the icebox, then open its tab in front, continuing the agent's conversation.
pub(crate) fn thaw(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Map<String, Value>,
    prompt: Option<&str>,
) -> Result<(), Failure> {
    let Some(iceboxed) = record.get("iceboxed").filter(|mark| !mark.is_null()) else {
        return Err(Failure::say(format!("{ws} is not iceboxed")));
    };
    let dropped = match iceboxed.get("dropped") {
        None | Some(Value::Null) => false,
        Some(Value::Array(repos)) => !repos.is_empty(),
        Some(Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_)) => true,
    };

    if dropped {
        return Err(Failure::Fallback);
    }
    with_state(ctx, |_ctx, state| {
        workspace(state, ws)?.shift_remove("iceboxed");

        Ok(())
    })?;
    let first = thaw_first_message(prompt);
    let record = read_workspace(ctx, ws)?;

    let opening = Opening {
        ws,
        record: &record,
        prompt: Some(&first),
        resume: true,
        focus: TabFocus::Foreground,
    };

    require_tab(ctx, &opening)?;
    log(ctx, &format!("{ws} thawed"));

    Ok(())
}

/// `overbridge thaw`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["prompt"], &[])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;

    thaw(
        ctx,
        &ws,
        &record,
        parsed.value("prompt").filter(|text| !text.is_empty()),
    )
}
