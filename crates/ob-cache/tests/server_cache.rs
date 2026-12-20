//! Every case of the retired TypeScript server cache, on a manual clock and fetches the test settles by hand.

use std::error::Error;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ob_cache::{Cache, GetOptions, ManualClock, Options, Served};
use pretty_assertions::assert_eq;
use tokio::sync::oneshot;

const OPTS: GetOptions = GetOptions::new(1_000, 10_000);

type Res = Result<(), Box<dyn Error>>;

type Settle = oneshot::Sender<Result<i64, String>>;

fn setup(tweak: impl FnOnce(&mut Options)) -> (Cache<i64>, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(0));
    let mut opts = Options {
        clock: Arc::<ManualClock>::clone(&clock),
        ..Options::default()
    };
    tweak(&mut opts);

    (Cache::new(opts), clock)
}

/// A lock held by a panicked test is still good for reading what it recorded.
fn held<Held>(lock: &Mutex<Held>) -> MutexGuard<'_, Held> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A fetcher the test settles by hand, counting its calls.
#[derive(Clone, Default)]
struct Gate(Arc<Mutex<Vec<Option<Settle>>>>);

impl Gate {
    fn fetch(
        &self,
    ) -> impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = Result<i64, String>> + Send>>
    + Send
    + use<> {
        let waiting = Arc::clone(&self.0);

        move || {
            let (tx, rx) = oneshot::channel();
            held(&waiting).push(Some(tx));

            Box::pin(async move { rx.await.ok().ok_or_else(|| "dropped".to_owned())? })
        }
    }

    fn calls(&self) -> usize {
        held(&self.0).len()
    }

    fn settle(&self, index: usize, value: i64) -> Res {
        held(&self.0)
            .get_mut(index)
            .and_then(Option::take)
            .ok_or("no such fetch to settle")?
            .send(Ok(value))
            .map_err(|unsent| format!("the fetch was dropped before {unsent:?}"))?;

        Ok(())
    }
}

/// Lets every task that can run, run: the stand-in for `await Bun.sleep(0)`.
async fn flush() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

fn ok(value: i64) -> impl FnOnce() -> std::future::Ready<Result<i64, String>> + Send {
    move || std::future::ready(Ok(value))
}

fn fail(msg: &'static str) -> impl FnOnce() -> std::future::Ready<Result<i64, String>> + Send {
    move || std::future::ready(Err(msg.to_owned()))
}

/// A fetch that returns 1, 2, 3 ... per call.
fn counter() -> impl Fn() -> std::future::Ready<Result<i64, String>> + Clone + Send + 'static {
    let total = Arc::new(AtomicI64::new(0));

    move || std::future::ready(Ok(total.fetch_add(1, Ordering::SeqCst).saturating_add(1)))
}

#[tokio::test(flavor = "current_thread")]
async fn callers_of_one_key_share_one_fetch() -> Res {
    let (cache, _) = setup(|_| {});
    let gate = Gate::default();
    let all: Vec<_> = (0..3)
        .map(|_| tokio::spawn(cache.get("k", gate.fetch(), OPTS)))
        .collect();
    flush().await;
    assert_eq!(gate.calls(), 1);
    gate.settle(0, 7)?;
    let mut got = Vec::new();

    for handle in all {
        got.push(handle.await.unwrap().unwrap());
    }

    assert_eq!(
        got.iter().map(|reply| reply.value).collect::<Vec<_>>(),
        [7, 7, 7]
    );
    assert_eq!(
        got.iter().map(|reply| reply.served).collect::<Vec<_>>(),
        [Served::Fresh, Served::Shared, Served::Shared]
    );
    let stats = cache.stats();
    assert_eq!((stats.fetches, stats.shared, stats.misses), (1, 2, 1));

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_value_inside_its_ttl_is_a_hit_past_it_a_fetch() {
    let (cache, clock) = setup(|_| {});
    let fetch = counter();

    assert_eq!(cache.get("k", fetch.clone(), OPTS).await.unwrap().value, 1);
    clock.tick(999);
    let hit = cache.get("k", fetch.clone(), OPTS).await.unwrap();
    assert_eq!((hit.value, hit.served), (1, Served::Hit));
    clock.tick(2);
    let fresh = cache.get("k", fetch, OPTS).await.unwrap();
    assert_eq!((fresh.value, fresh.served), (2, Served::Fresh));
}

#[tokio::test(flavor = "current_thread")]
async fn age_counts_from_the_start_of_the_fetch() {
    let (cache, clock) = setup(|_| {});
    let shared = Arc::<ManualClock>::clone(&clock);
    let counter = Arc::new(AtomicI64::new(0));
    let fetch = move || {
        shared.tick(400);

        std::future::ready(Ok::<_, String>(counter.fetch_add(1, Ordering::SeqCst) + 1))
    };

    cache.get("k", fetch.clone(), OPTS).await.unwrap();
    clock.tick(600);

    assert_eq!(
        cache.get("k", fetch, OPTS).await.unwrap().served,
        Served::Fresh
    );
}

#[tokio::test(flavor = "current_thread")]
async fn swr_serves_the_stale_value_at_once_and_refetches_behind_it() -> Res {
    let (cache, clock) = setup(|_| {});
    let gate = Gate::default();
    let first = tokio::spawn(cache.get("k", gate.fetch(), OPTS));
    flush().await;
    gate.settle(0, 1)?;
    first.await.unwrap().unwrap();
    clock.tick(5_000);

    let mut stale = cache.get("k", gate.fetch(), OPTS.swr()).await.unwrap();
    assert_eq!((stale.value, stale.served), (1, Served::Stale));
    tokio::spawn(stale.refresh.take().unwrap());
    flush().await;
    assert_eq!(gate.calls(), 2);
    gate.settle(1, 2)?;
    flush().await;
    let hit = cache.get("k", gate.fetch(), OPTS).await.unwrap();

    assert_eq!((hit.value, hit.served), (2, Served::Hit));

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_value_past_the_stale_limit_is_waited_for_even_with_swr() {
    let (cache, clock) = setup(|_| {});
    cache.get("k", ok(1), OPTS).await.unwrap();
    clock.tick(20_000);
    let got = cache.get("k", ok(2), OPTS.swr()).await.unwrap();

    assert_eq!((got.value, got.served), (2, Served::Fresh));
}

#[tokio::test(flavor = "current_thread")]
async fn an_expired_value_inside_its_ttl_is_fetched_again_and_served_stale_when_that_fails() {
    let (cache, _) = setup(|_| {});
    let fetch = counter();
    cache.get("k", fetch.clone(), OPTS).await.unwrap();
    assert_eq!(
        cache.get("k", fetch.clone(), OPTS).await.unwrap().served,
        Served::Hit
    );
    cache.expire("k");
    assert_eq!(cache.get("k", fetch, OPTS).await.unwrap().value, 2);
    cache.expire("k");

    let got = cache.get("k", fail("down"), OPTS).await.unwrap();

    assert_eq!(
        (got.value, got.served, got.error.as_deref()),
        (2, Served::Stale, Some("down"))
    );
    cache.expire("none");
}

#[tokio::test(flavor = "current_thread")]
async fn a_failure_keeps_the_last_good_value_and_backs_off_doubling_to_a_cap() {
    let (cache, clock) = setup(|opts| {
        opts.backoff_base_ms = 100;
        opts.backoff_max_ms = 250;
    });
    cache.get("k", ok(1), OPTS).await.unwrap();
    clock.tick(2_000);
    let calls = Arc::new(AtomicI64::new(0));
    let bad = || {
        let calls = Arc::clone(&calls);

        move || {
            calls.fetch_add(1, Ordering::SeqCst);

            std::future::ready(Err::<i64, _>("offline".to_owned()))
        }
    };

    let first = cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(
        (first.value, first.served, first.error.as_deref()),
        (1, Served::Stale, Some("offline"))
    );
    clock.tick(50);
    assert_eq!(
        cache.get("k", bad(), OPTS).await.unwrap().served,
        Served::Stale
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    clock.tick(60);
    cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    clock.tick(150);
    cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    clock.tick(60);
    cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(cache.stats().key("k").unwrap().failures, 3);
    // the third failure waits base * 4 = 400, cut to the 250 cap
    clock.tick(249);
    cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    clock.tick(1);
    cache.get("k", bad(), OPTS).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test(flavor = "current_thread")]
async fn a_key_that_never_succeeded_throws_its_error() {
    let (cache, _) = setup(|_| {});

    assert_eq!(
        cache.get("k", fail("nope"), OPTS).await.unwrap_err().0,
        "nope"
    );
    assert_eq!(cache.get("k", ok(1), OPTS).await.unwrap_err().0, "nope");
}

#[tokio::test(flavor = "current_thread")]
async fn a_success_clears_the_backoff() {
    let (cache, clock) = setup(|opts| opts.backoff_base_ms = 100);
    cache.get("k", fail("first"), OPTS).await.unwrap_err();
    clock.tick(2_000);
    cache.get("k", fail("x"), OPTS).await.unwrap_err();
    clock.tick(200);

    assert_eq!(cache.get("k", ok(3), OPTS).await.unwrap().value, 3);
    let stat = cache.stats().key("k").unwrap().clone();
    assert_eq!((stat.at_ms, stat.failures), (Some(2_200), 0));
}

#[tokio::test(flavor = "current_thread")]
async fn force_skips_the_ttl_and_always_fetches() {
    let (cache, clock) = setup(|_| {});
    let fetch = counter();
    cache.get("k", fetch.clone(), OPTS).await.unwrap();
    clock.tick(10);
    let got = cache.get("k", fetch, OPTS.force()).await.unwrap();

    assert_eq!((got.value, got.served), (2, Served::Fresh));
}

#[tokio::test(flavor = "current_thread")]
async fn force_never_hands_back_a_fetch_that_began_before_the_call() -> Res {
    let (cache, _) = setup(|_| {});
    let gate = Gate::default();
    let early = tokio::spawn(cache.get("k", gate.fetch(), OPTS));
    let forced = tokio::spawn(cache.get("k", gate.fetch(), OPTS.force()));
    flush().await;
    assert_eq!(gate.calls(), 1);
    gate.settle(0, 1)?;
    flush().await;
    assert_eq!(gate.calls(), 2);
    gate.settle(1, 2)?;

    assert_eq!(early.await.unwrap().unwrap().value, 1);
    let got = forced.await.unwrap().unwrap();
    assert_eq!((got.value, got.served), (2, Served::Fresh));

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_forced_call_with_nothing_running_registers_its_fetch_at_call_time() -> Res {
    let (cache, _) = setup(|_| {});
    let gate = Gate::default();
    let first = cache.get("k", gate.fetch(), OPTS.force());
    assert!(cache.stats().key("k").unwrap().in_flight);
    let first = tokio::spawn(first);
    let second = tokio::spawn(cache.get("k", gate.fetch(), OPTS.force()));
    flush().await;
    gate.settle(0, 7)?;
    flush().await;
    gate.settle(1, 8)?;

    assert_eq!(first.await.unwrap().unwrap().value, 7);
    assert_eq!(second.await.unwrap().unwrap().value, 8);
    assert_eq!(gate.calls(), 2);

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn forced_callers_meanwhile_share_the_one_follow_up_fetch() -> Res {
    let (cache, _) = setup(|_| {});
    let gate = Gate::default();
    tokio::spawn(cache.get("k", gate.fetch(), OPTS));
    let first = tokio::spawn(cache.get("k", gate.fetch(), OPTS.force()));
    let second = tokio::spawn(cache.get("k", gate.fetch(), OPTS.force()));
    flush().await;
    gate.settle(0, 1)?;
    flush().await;
    gate.settle(1, 2)?;

    assert_eq!(
        [
            first.await.unwrap().unwrap().value,
            second.await.unwrap().unwrap().value
        ],
        [2, 2]
    );
    assert_eq!(gate.calls(), 2);
    assert_eq!(cache.stats().shared, 1);

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn expired_refetches_a_young_value_but_still_shares_a_running_fetch() -> Res {
    let (cache, _) = setup(|_| {});
    let gate = Gate::default();
    let first = tokio::spawn(cache.get("k", gate.fetch(), OPTS));
    flush().await;
    gate.settle(0, 1)?;
    first.await.unwrap().unwrap();
    let left = tokio::spawn(cache.get("k", gate.fetch(), OPTS.expired()));
    let right = tokio::spawn(cache.get("k", gate.fetch(), OPTS.expired()));
    flush().await;
    assert_eq!(gate.calls(), 2);
    gate.settle(1, 2)?;

    assert_eq!(
        [
            left.await.unwrap().unwrap().value,
            right.await.unwrap().unwrap().value
        ],
        [2, 2]
    );

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn on_error_hears_every_failed_fetch_even_one_whose_caller_gets_a_stale_value() {
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&heard);
    let (cache, clock) = setup(move |opts| {
        opts.on_error = Some(Arc::new(move |key, msg| {
            sink.lock().unwrap().push(format!("{key}: {msg}"));
        }));
    });
    cache.get("k", ok(1), OPTS).await.unwrap();
    clock.tick(2_000);
    cache.get("k", fail("offline"), OPTS).await.unwrap();

    assert_eq!(*heard.lock().unwrap(), ["k: offline"]);
}

#[tokio::test(flavor = "current_thread")]
async fn no_more_fetches_run_at_once_than_the_limit_and_a_finished_one_frees_its_slot() -> Res {
    let (cache, _) = setup(|opts| opts.max_in_flight = 2);
    let gate = Gate::default();
    let all: Vec<_> = ["a", "b", "c", "d"]
        .into_iter()
        .map(|key| tokio::spawn(cache.get(key, gate.fetch(), OPTS)))
        .collect();
    flush().await;
    assert_eq!(gate.calls(), 2);
    let stats = cache.stats();
    assert_eq!((stats.in_flight, stats.queued), (2, 2));
    gate.settle(0, 1)?;
    flush().await;
    assert_eq!(gate.calls(), 3);
    gate.settle(1, 1)?;
    gate.settle(2, 1)?;
    flush().await;
    gate.settle(3, 1)?;

    for handle in all {
        handle.await.unwrap().unwrap();
    }
    let stats = cache.stats();
    assert_eq!((stats.in_flight, stats.queued), (0, 0));
    assert!(!cache.busy());

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn the_oldest_idle_entry_goes_once_the_cap_is_passed() {
    let (cache, _) = setup(|opts| opts.max_entries = 2);

    for key in ["a", "b", "c"] {
        cache.get(key, ok(1), OPTS).await.unwrap();
    }

    assert_eq!(
        cache
            .stats()
            .keys
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["b", "c"]
    );
}
