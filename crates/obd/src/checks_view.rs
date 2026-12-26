use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_checks::{live_queue, queue_model, ticket_pids};
use ob_proto::gui::check_queue::CheckQueue;

use crate::files::pid_alive;

pub(crate) fn current(meta: &Path) -> CheckQueue {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let dir = meta.join("check-queue");
    let alive: HashSet<i64> = ticket_pids(&dir)
        .into_iter()
        .filter(|pid| u32::try_from(*pid).is_ok_and(pid_alive))
        .collect();

    queue_model(&live_queue(meta, &dir, &alive, now_ms).rows, now_ms)
}
