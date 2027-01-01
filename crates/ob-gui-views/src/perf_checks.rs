use ob_proto::gui::check_queue::{CheckQueue, QueuedCheck};

use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::slot::Slot;

/// The live queue, as counted by the title bar and the Perf view list.
#[derive(Debug, Default)]
pub struct PerfChecks {
    queue: Slot<CheckQueue>,
}

impl PerfChecks {
    /// Queued and running.
    #[must_use]
    pub fn total(&self) -> usize {
        self.checks().len()
    }

    /// Running checks past their estimate.
    #[must_use]
    pub fn late(&self) -> usize {
        self.checks()
            .iter()
            .filter(|check| {
                check.running
                    && check
                        .estimate_ms
                        .is_some_and(|estimate| check.elapsed_ms > estimate)
            })
            .count()
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        self.queue.refresh(fetch, key)
    }

    fn checks(&self) -> &[QueuedCheck] {
        self.queue
            .model()
            .map_or(&[], |queue| queue.checks.as_slice())
    }
}
