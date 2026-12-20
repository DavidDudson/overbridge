//! `watch effect prs`: refresh the @prs list through obd when the watch is on (the refresh half of `preTick` in `src/watch-effect.ts`).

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

    Ok(Value::Bool(
        ctx.obd
            .and_then(|api| api.call("POST", "/refresh/prlist/prs", None))
            .is_some_and(|answer| answer.status == 200),
    ))
}
