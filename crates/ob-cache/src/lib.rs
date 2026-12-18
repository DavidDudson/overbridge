//! The server's cache: single flight per key, TTL, stale-while-revalidate, cached errors with backoff and a global
//! limit on fetches in flight. A port of `src/server-cache.ts`.
//!
//! Runtime-free: the crate depends on `std` alone. A flight is a shared future that every waiter polls
//! cooperatively, so no task is spawned and any executor can drive it. The clock is injected, so tests need no timers.
//!
//! One difference from the original, forced by having no executor to spawn on: a stale-while-revalidate call returns
//! the stale value with a [`Refresh`] future. The refetch makes progress while anything polls it (that future, or
//! any later call for the key); spawn it to run it in the background.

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

/// Locks a mutex, reading through a poisoned one: the cache's state is a set of plain counters and values that a
/// panicking fetch cannot leave half-written.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
