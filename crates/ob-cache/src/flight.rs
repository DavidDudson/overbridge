//! A future that many callers wait on and any of them may drive: the runtime-free stand-in for a shared promise.

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Wake, Waker};

use crate::cache::CacheError;
use crate::lock;

type Work<T> = Pin<Box<dyn Future<Output = Result<T, CacheError>> + Send>>;

struct State<T> {
    work: Option<Work<T>>,
    result: Option<Result<T, CacheError>>,
    /// Someone is inside `work.poll` right now; the others only register to be woken.
    polling: bool,
    waiters: Vec<Waker>,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    /// Set by a wake that arrives while the work is being polled, so the poller polls again instead of sleeping.
    woken: AtomicBool,
}

impl<T: Send + 'static> Wake for Shared<T> {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::SeqCst);
        let waiters = std::mem::take(&mut lock(&self.state).waiters);

        for waiter in waiters {
            waiter.wake();
        }
    }
}

/// One piece of work and everyone waiting for its result. Cloning shares it.
pub(crate) struct Flight<T>(Arc<Shared<T>>);

impl<T> Clone for Flight<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Clone + Send + 'static> Flight<T> {
    pub(crate) fn new(work: Work<T>) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                work: Some(work),
                result: None,
                polling: false,
                waiters: Vec::new(),
            }),
            woken: AtomicBool::new(false),
        }))
    }

    /// Resolves with the work's result; every waiter gets a clone of it.
    pub(crate) fn wait(&self) -> impl Future<Output = Result<T, CacheError>> + Send + use<T> {
        let this = self.clone();

        poll_fn(move |cx| this.poll(cx))
    }

    fn poll(&self, cx: &Context<'_>) -> Poll<Result<T, CacheError>> {
        let waker = Waker::from(Arc::clone(&self.0));

        loop {
            let mut state = lock(&self.0.state);

            if let Some(done) = &state.result {
                return Poll::Ready(done.clone());
            }

            if !state
                .waiters
                .iter()
                .any(|waiter| waiter.will_wake(cx.waker()))
            {
                state.waiters.push(cx.waker().clone());
            }

            if state.polling {
                return Poll::Pending;
            }
            let Some(mut work) = state.work.take() else {
                return Poll::Pending;
            };
            state.polling = true;
            drop(state);
            self.0.woken.store(false, Ordering::SeqCst);
            let polled = work.as_mut().poll(&mut Context::from_waker(&waker));
            let mut state = lock(&self.0.state);
            state.polling = false;

            if let Some(outcome) = self.settle(state, polled, work) {
                return outcome;
            }
        }
    }

    /// Records one poll of the work: the result wakes every waiter; a pending poll puts the work back and
    /// finishes only when no wake arrived meanwhile. `None` means poll again.
    fn settle(
        &self,
        mut state: MutexGuard<'_, State<T>>,
        polled: Poll<Result<T, CacheError>>,
        work: Work<T>,
    ) -> Option<Poll<Result<T, CacheError>>> {
        match polled {
            Poll::Ready(done) => {
                state.result = Some(done.clone());
                let waiters = std::mem::take(&mut state.waiters);
                drop(state);

                for waiter in waiters {
                    waiter.wake();
                }

                Some(Poll::Ready(done))
            }
            Poll::Pending => {
                state.work = Some(work);
                drop(state);

                (!self.0.woken.swap(false, Ordering::SeqCst)).then_some(Poll::Pending)
            }
        }
    }
}
