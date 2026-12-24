//! The server's cache: single flight per key, TTL, stale-while-revalidate, cached errors with backoff and a global
//! limit on fetches in flight.
//!
//! Runtime-free (`std` alone): waiters poll a shared flight, so any executor can drive it; the clock is injected.
//! A stale-while-revalidate call returns a [`Refresh`] future: spawn it to refetch in the background.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod cache;
mod clock;
mod flight;
mod limiter;

pub use cache::{
    Cache, CacheError, GetFuture, GetOptions, Got, KeyStats, OnError, Options, Refresh, Served,
    Stats,
};
pub use clock::{Clock, ManualClock, SystemClock};

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Reads through a poisoned mutex: a panicking fetch cannot leave the cache's counters and values half-written.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
