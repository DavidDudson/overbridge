//! `watch effect prs`: refresh the @prs list through obd when the watch is on.

use crate::journal;
use ob_automation::Note;
use serde_json::Value;

use crate::Ctx;
use crate::block::watch_enabled;
use crate::failure::Failure;
use crate::hosted::SessionApi as _;

/// Whether obd served the refresh; false when the watch is off or obd did not answer (the list's own age then decides).
pub(crate) fn tick(ctx: &Ctx<'_>) -> Result<Value, Failure> {
    if !watch_enabled(ctx)? {
        return Ok(Value::Bool(false));
    }

    let refreshed = ctx
        .obd
        .and_then(|api| api.call("POST", "/refresh/prlist/prs", None))
        .is_some_and(|answer| answer.status == 200);
    let why = if refreshed {
        "refreshed the PR list"
    } else {
        "the server did not refresh the PR list"
    };
    journal(ctx).note(&Note::idle(("watch", "prs"), why));

    Ok(Value::Bool(refreshed))
}
