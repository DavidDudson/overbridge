//! Cost of one `get` on a warm key (a hit) and on a key that always refetches (a miss with an instant fetch).
//! `bun crates/ob-cache/examples/bench.ts` times the TypeScript original the same way.
//! Run: `cargo run --release -p ob-cache --example bench`.

use std::io::Write as _;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Instant;

use ob_cache::{Cache, GetOptions, Options};

const RUNS: u32 = 200_000;

/// Runs a future that never really waits: every fetch here is ready at once.
fn block_on<F: Future>(future: F) -> Option<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut future = pin!(future);

    for _ in 0..8 {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return Some(output);
        }
    }

    None
}

fn per_call_ns(mut one: impl FnMut()) -> f64 {
    for _ in 0..1_000 {
        one();
    }
    let start = Instant::now();

    for _ in 0..RUNS {
        one();
    }

    start.elapsed().as_secs_f64() * 1e9 / f64::from(RUNS)
}

fn main() -> std::io::Result<()> {
    let cache: Cache<u64> = Cache::new(Options::default());
    let hit = GetOptions::new(i64::MAX / 4, i64::MAX / 4);
    let miss = GetOptions::new(0, 0);
    block_on(cache.get("warm", || std::future::ready(Ok::<_, String>(1)), hit));

    let hit_ns = per_call_ns(|| {
        std::hint::black_box(block_on(cache.get(
            "warm",
            || std::future::ready(Ok::<_, String>(1)),
            hit,
        )));
    });
    let miss_ns = per_call_ns(|| {
        std::hint::black_box(block_on(cache.get(
            "cold",
            || std::future::ready(Ok::<_, String>(1)),
            miss,
        )));
    });

    writeln!(
        std::io::stdout().lock(),
        "rust hit_ns={hit_ns:.0} miss_ns={miss_ns:.0}"
    )
}
