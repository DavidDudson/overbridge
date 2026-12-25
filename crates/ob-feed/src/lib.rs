//! The client half of `GET /events` for the GUI and the TUI, which both render obd's state and keep none of their own.
//!
//! Everything but [`link`] is pure, so a frontend tests its reaction to a stream by feeding bytes. Keep one [`Feed`] across reconnects:
//! [`Feed::resume_id`] is the `Last-Event-ID` to send, and the daemon answers with what was missed or with a [`Update::Reload`].

mod feed;
mod frame;
pub mod link;

pub use feed::{Feed, Update};
pub use frame::{Frame, Frames, OVERFLOW};
pub use link::Backoff;
