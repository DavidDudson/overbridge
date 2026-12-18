//! A counting limit with a first-in first-out queue. A finishing holder hands its slot straight to the next waiter.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use crate::lock;

struct Slot {
    granted: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

struct State {
    active: usize,
    waiting: VecDeque<Arc<Slot>>,
}

pub(crate) struct Limiter {
    max: usize,
    state: Mutex<State>,
}

impl Limiter {
    pub(crate) fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max: max.max(1),
            state: Mutex::new(State {
                active: 0,
                waiting: VecDeque::new(),
            }),
        })
    }

    /// Resolves once a slot is free; the slot is held until the [`Permit`] drops.
    pub(crate) fn acquire(self: &Arc<Self>) -> Acquire {
        Acquire {
            limiter: Arc::clone(self),
            slot: None,
            done: false,
        }
    }

    /// Fetches running and fetches waiting for a slot.
    pub(crate) fn counts(&self) -> (usize, usize) {
        let state = lock(&self.state);

        (state.active, state.waiting.len())
    }

    fn release(&self) {
        let next = {
            let mut state = lock(&self.state);

            state.waiting.pop_front().map_or_else(
                || {
                    state.active = state.active.saturating_sub(1);

                    None
                },
                |slot| {
                    slot.granted.store(true, Ordering::SeqCst);

                    Some(slot)
                },
            )
        };

        if let Some(waker) = next.and_then(|candidate| lock(&candidate.waker).take()) {
            waker.wake();
        }
    }
}

/// A held slot.
pub(crate) struct Permit(Arc<Limiter>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.release();
    }
}

pub(crate) struct Acquire {
    limiter: Arc<Limiter>,
    slot: Option<Arc<Slot>>,
    done: bool,
}

impl Future for Acquire {
    type Output = Permit;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Permit> {
        let limiter = Arc::clone(&self.limiter);
        let mut state = lock(&limiter.state);

        if let Some(slot) = self.slot.clone() {
            // the waker is stored under the state lock, so a grant cannot slip between the check and the store
            let granted = slot.granted.load(Ordering::SeqCst);
            if !granted {
                *lock(&slot.waker) = Some(cx.waker().clone());
            }
            drop(state);
            if granted {
                self.done = true;

                return Poll::Ready(Permit(limiter));
            }

            return Poll::Pending;
        }

        if state.active < limiter.max {
            state.active = state.active.saturating_add(1);
            drop(state);
            self.done = true;

            return Poll::Ready(Permit(Arc::clone(&limiter)));
        }
        let slot = Arc::new(Slot {
            granted: AtomicBool::new(false),
            waker: Mutex::new(Some(cx.waker().clone())),
        });
        state.waiting.push_back(Arc::clone(&slot));
        drop(state);
        self.slot = Some(slot);

        Poll::Pending
    }
}

impl Drop for Acquire {
    fn drop(&mut self) {
        let Some(slot) = self.slot.take().filter(|_| !self.done) else {
            return;
        };
        let mut state = lock(&self.limiter.state);
        state.waiting.retain(|waiting| !Arc::ptr_eq(waiting, &slot));
        drop(state);
        let granted = slot.granted.load(Ordering::SeqCst);

        // granted but never taken: pass the slot on
        if granted {
            self.limiter.release();
        }
    }
}
