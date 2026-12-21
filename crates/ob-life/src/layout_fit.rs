//! `overbridge layout fit <pane id> <rows>`: record the rows a panel pane needs and fit every panel height to them.
//!
//! It is the command the daemon's `fit-heights` action runs.

use ob_action::is_pane_id;

use crate::Ctx;
use crate::failure::Failure;

const USAGE: &str = "usage: overbridge layout fit <pane id> <rows>";

/// `overbridge layout fit`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let [pane, rows] = words else {
        return Err(Failure::say(USAGE));
    };
    let Ok(rows) = rows.parse::<u32>() else {
        return Err(Failure::say(USAGE));
    };
    if !is_pane_id(pane) {
        return Err(Failure::say(USAGE));
    }
    if !ctx.mux.set_pane_rows(pane, rows) {
        return Err(Failure::say(format!("could not record the rows of {pane}")));
    }
    if !ctx.tabs.fit_heights() {
        return Err(Failure::say("no client attached to fit the panel height"));
    }

    Ok(())
}
