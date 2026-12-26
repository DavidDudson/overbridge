//! A check's part of the workspace's outcome record. Best effort, as the history is.

use std::path::Path;

use ob_fs::outcome::{self, CheckCall, CheckResult};
use ob_proto::history::ReuseOutcome;
use ob_shellview::redact_command;

use crate::args::Target;
use crate::record::{Ended, Run};

pub(crate) fn ran(meta: &Path, run: &Run<'_>) {
    let result = match (&run.ended, run.exit) {
        (Ended::Killed, _) => CheckResult::Killed,
        (Ended::Exited { .. }, 0) => CheckResult::Passed,
        (Ended::Exited { .. }, _) => CheckResult::Failed,
    };
    // a run that never started has no end, and counts as no run
    let Some(ended) = run.ended_ms else {
        return;
    };
    let call = CheckCall::Ran {
        result,
        run_ms: u64::try_from(ended.saturating_sub(run.started_ms)).unwrap_or_default(),
    };

    write(
        meta,
        (&run.ticket.ws, &run.ticket.repo),
        &run.ticket.command,
        call,
        ended,
    );
}

pub(crate) fn reused(meta: &Path, target: &Target, command: &str, how: ReuseOutcome, at: i64) {
    let result = match how {
        ReuseOutcome::Reused => CheckResult::Passed,
        ReuseOutcome::Replayed => CheckResult::Failed,
    };

    write(
        meta,
        (&target.ws, &target.repo),
        command,
        CheckCall::Reused(result),
        at,
    );
}

fn write(meta: &Path, (ws, repo): (&str, &str), command: &str, call: CheckCall, at: i64) {
    let command = redact_command(command);
    let at = u64::try_from(at).unwrap_or_default();

    drop(outcome::update(meta, ws, repo, at, |layer| {
        layer.check(&command, call, at);
    }));
}
