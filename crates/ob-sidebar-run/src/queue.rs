//! The check queue as the cards show it.

use std::path::PathBuf;

use ob_checkq::ticket::{
    Ticket as Queued, comparator_for, read_overrides, read_tickets, split_queue,
};
use ob_sidebar::{QueueView, Ticket};

type Alive<'a> = dyn Fn(i64) -> bool + 'a;

/// Tickets of `<meta>/check-queue` with a live owner: running and waiting.
pub struct QueueRead<'a> {
    dir: PathBuf,
    alive: Box<Alive<'a>>,
}

impl std::fmt::Debug for QueueRead<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("QueueRead")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl<'a> QueueRead<'a> {
    /// `alive` tells whether a ticket's owner runs.
    #[must_use]
    pub fn new(dir: PathBuf, alive: Box<Alive<'a>>) -> Self {
        Self { dir, alive }
    }

    /// Sorts only live tickets, so a dead ticket from an older build cannot change the order.
    #[must_use]
    pub fn read(&self) -> QueueView {
        let overrides = read_overrides(&self.dir);
        let (mut live, _dead) = split_queue(read_tickets(&self.dir, &overrides), &self.alive);
        let cmp = comparator_for(&live, &overrides);

        live.sort_by(|left, right| cmp.compare(left, right));

        let (running, waiting): (Vec<_>, Vec<_>) = live.iter().partition(|item| item.is_running());
        let named = |tickets: Vec<&Queued>| {
            tickets
                .into_iter()
                .map(|item| Ticket {
                    ws: item.ws.clone(),
                    heavy: item.is_heavy(),
                })
                .collect()
        };

        QueueView {
            running: named(running),
            waiting: named(waiting),
        }
    }
}
