use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

#[derive(Debug)]
pub(crate) struct Task<Answer> {
    answer: Receiver<Answer>,
}

impl<Answer: Send + 'static> Task<Answer> {
    pub(crate) fn start(work: impl FnOnce() -> Answer + Send + 'static) -> Self {
        let (send, answer) = channel();

        thread::spawn(move || {
            // the pane may have quit and dropped the receiver
            drop(send.send(work()));
        });

        Self { answer }
    }

    /// The answer once there is one; `lost` when the thread ended without answering.
    pub(crate) fn poll(&self, lost: impl FnOnce() -> Answer) -> Option<Answer> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(lost()),
        }
    }
}
