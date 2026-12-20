//! A job on its own thread whose answer the pane polls: the pane keeps drawing while `gh` or a child runs.

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

/// What a thread will send.
#[derive(Debug)]
pub(crate) struct Task<Answer> {
    answer: Receiver<Answer>,
}

impl<Answer: Send + 'static> Task<Answer> {
    /// Run `work` on a thread.
    pub(crate) fn start(work: impl FnOnce() -> Answer + Send + 'static) -> Self {
        let (send, answer) = channel();

        thread::spawn(move || {
            // the pane may have quit and dropped the receiver
            drop(send.send(work()));
        });

        Self { answer }
    }

    /// The answer once there is one; `lost` when the thread ended without giving it.
    pub(crate) fn poll(&self, lost: impl FnOnce() -> Answer) -> Option<Answer> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(lost()),
        }
    }
}
