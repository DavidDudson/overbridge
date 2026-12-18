//! `overbridge model <name> <model>|default [--fresh] [--force]`: restart the agent on another model (`switchModel` in
//! `src/relaunch.ts`). Without a model it prints the current one, which layers the root config's `agent-launch`: TypeScript's.

use ob_pty::supervise::SessionMode;
use ob_ws::{DEFAULT_MODEL, model_fault, with_model};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::relaunch::{Change, Options, current_launch, relaunch};
use crate::state::{read_workspace, require_ws};

const USAGE: &str = "usage: overbridge model <name> [<model>|default] [--fresh] [--force]";

/// `overbridge model`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &[], &["fresh", "force"])?;
    let (asked, model) = match parsed.positionals.as_slice() {
        [asked] => (asked, None),
        [asked, model] => (asked, Some(model)),
        _ => return Err(Failure::say(USAGE)),
    };
    let ws = require_ws(ctx, Some(asked))?;
    let Some(model) = model else {
        return Err(Failure::Fallback);
    };
    let chosen = (model != DEFAULT_MODEL).then_some(model.as_str());

    if let Some(fault) = chosen.and_then(model_fault) {
        return Err(Failure::say(format!("model '{model}': {fault}")));
    }
    let record = read_workspace(ctx, &ws)?;
    let launch = with_model(&current_launch(&record)?, chosen);
    let next = format!(
        "`overbridge model {ws} {model}` restarted the agent on {}; carry on with the task in progress",
        chosen.unwrap_or("its default model")
    );
    let handoff = relaunch(
        ctx,
        &ws,
        &record,
        &Options {
            launch,
            change: Change::Model,
            next: Some(&next),
            prompt: None,
            session: if parsed.flag("fresh") {
                SessionMode::Fresh
            } else {
                SessionMode::Continue
            },
            force: parsed.flag("force"),
        },
    )?;

    writeln!(ctx.out, "relaunching {ws} on {model}; handoff at {handoff}")
        .map_err(|_closed| Failure::Fallback)
}
