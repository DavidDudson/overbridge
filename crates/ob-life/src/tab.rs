//! `overbridge tab <name> [--prompt text]`: start a workspace's agent if none runs; an iceboxed one is thawed (`thaw.rs`).

use ob_ws::LaunchRole;

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::opening::{Opening, require_tab};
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

/// Start `ws`'s agent on `prompt` (else `default_prompt`), thawing an iceboxed one.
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

    let opening = Opening {
        ws,
        prompt: prompt.or(default_prompt),
        resume: false,
        role: LaunchRole::Implementer,
    };

    require_tab(ctx, &opening)
}
