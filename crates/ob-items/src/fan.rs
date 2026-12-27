//! Runs independent work on a few scoped threads and keeps its order.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{panic, thread};

/// Caps one call's threads: the server shares the machine with agents and builds.
const WIDTH: usize = 8;

/// `work` of each index below `count`, in index order, on at most `WIDTH` threads.
#[expect(
    clippy::needless_collect,
    reason = "every thread starts before the first join"
)]
pub(crate) fn fan_out<Out: Send>(count: usize, work: impl Fn(usize) -> Out + Sync) -> Vec<Out> {
    let width = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(WIDTH)
        .min(count);
    let next = AtomicUsize::new(0);
    let run = || {
        std::iter::from_fn(|| {
            let at = next.fetch_add(1, Ordering::Relaxed);
            (at < count).then(|| (at, work(at)))
        })
        .collect::<Vec<_>>()
    };
    let mut done: Vec<(usize, Out)> = thread::scope(|scope| {
        let handles: Vec<_> = (0..width).map(|_| scope.spawn(run)).collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panicked| panic::resume_unwind(panicked))
            })
            .collect()
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, out)| out).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn results_keep_the_order_of_their_indices() {
        let doubled = fan_out(100, |at| at.saturating_mul(2));

        assert_eq!(doubled, (0..200).step_by(2).collect::<Vec<_>>());
        assert_eq!(fan_out(0, |at| at), [0_usize; 0]);
    }
}
