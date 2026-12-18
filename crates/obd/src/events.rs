//! The push channel: `GET /events` is a Server-Sent Events stream of the cache keys that changed.
//!
//! Port of `src/server-events.ts`.
//! The cache stays in the TS server for now, so it posts each change to `POST /events/publish` and this hub fans it out.

use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use hyper::body::{Body, Frame};
use ob_proto::gui::SCHEMA_VERSION;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval_at};

/// A comment frame every so often: it shows a client the server is alive and lets the server notice a dead one.
pub const HEARTBEAT: Duration = Duration::from_secs(15);
pub const HEARTBEAT_FRAME: &str = ": ping\n\n";
pub const CONNECTED_FRAME: &str = ": connected\n\n";

/// The first frame of every stream: the GUI schema version, before any `changed`. Same text as `helloFrame()` in `src/gui-model.ts`.
#[must_use]
pub fn hello_frame() -> String {
    format!("event: hello\ndata: {{\"schemaVersion\":{SCHEMA_VERSION}}}\n\n")
}

/// A client that falls this many frames behind is dropped, so one stuck pane cannot hold memory.
const BACKLOG: usize = 64;

/// One change as an SSE frame.
#[must_use]
pub fn changed_frame(key: &str) -> String {
    format!("event: changed\ndata: {}\n\n", json!({ "key": key }))
}

/// The subscribers of `/events`.
#[derive(Debug, Default)]
pub struct Events {
    subscribers: Mutex<Vec<mpsc::Sender<Bytes>>>,
}

/// Send a heartbeat frame every `heartbeat` until the subscriber is gone or full.
async fn beat_heartbeats(beat: mpsc::WeakSender<Bytes>, heartbeat: Duration) {
    let now = tokio::time::Instant::now();
    let mut tick = interval_at(now.checked_add(heartbeat).unwrap_or(now), heartbeat);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(tx) = beat.upgrade() else { break };
        if tx
            .try_send(Bytes::from_static(HEARTBEAT_FRAME.as_bytes()))
            .is_err()
        {
            break;
        }
    }
}

impl Events {
    /// Add a subscriber: its stream starts with the connected frame and carries a heartbeat every `heartbeat`.
    pub fn subscribe(&self, heartbeat: Duration) -> EventStream {
        let (tx, rx) = mpsc::channel(BACKLOG);
        for first in [
            Bytes::from(hello_frame()),
            Bytes::from_static(CONNECTED_FRAME.as_bytes()),
        ] {
            let _sent = tx.try_send(first).is_ok();
        }
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.push(tx.clone());
        }
        // weak, so the hub dropping its sender is what ends the stream, not this task
        let beat = tx.downgrade();
        tokio::spawn(beat_heartbeats(beat, heartbeat));
        EventStream { rx }
    }

    /// Send `key` changed to every subscriber; one whose stream is closed or far behind is dropped.
    pub fn publish(&self, key: &str) {
        let frame = Bytes::from(changed_frame(key));
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.retain(|tx| tx.try_send(frame.clone()).is_ok());
        }
    }

    /// How many streams are open.
    #[must_use]
    pub fn count(&self) -> usize {
        self.subscribers.lock().map_or(0, |mut subs| {
            subs.retain(|tx| !tx.is_closed());
            subs.len()
        })
    }

    /// End every stream, so the connections holding them can finish.
    pub fn close_all(&self) {
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.clear();
        }
    }
}

/// An SSE response body: frames until the hub drops it or the client goes.
#[derive(Debug)]
pub struct EventStream {
    rx: mpsc::Receiver<Bytes>,
}

impl EventStream {
    /// The next frame, or none once the stream has ended.
    pub async fn next(&mut self) -> Option<Bytes> {
        self.rx.recv().await
    }
}

impl Body for EventStream {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.rx
            .poll_recv(cx)
            .map(|item| item.map(|right| Ok(Frame::data(right))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn text(stream: &mut EventStream) -> String {
        String::from_utf8(stream.next().await.unwrap().to_vec()).unwrap()
    }

    #[test]
    fn a_change_is_one_event_frame() {
        assert_eq!(
            changed_frame("top:w1"),
            "event: changed\ndata: {\"key\":\"top:w1\"}\n\n"
        );
        assert_eq!(
            changed_frame("a\"b"),
            "event: changed\ndata: {\"key\":\"a\\\"b\"}\n\n"
        );
    }

    #[tokio::test]
    async fn every_subscriber_hears_a_change_after_its_hello_and_connected_frames() {
        let ev = Events::default();
        let (mut left, mut right) = (ev.subscribe(HEARTBEAT), ev.subscribe(HEARTBEAT));
        assert_eq!(ev.count(), 2);
        ev.publish("perf");
        for stream in [&mut left, &mut right] {
            assert_eq!(
                text(stream).await,
                "event: hello\ndata: {\"schemaVersion\":1}\n\n"
            );
            assert_eq!(text(stream).await, CONNECTED_FRAME);
            assert_eq!(
                text(stream).await,
                "event: changed\ndata: {\"key\":\"perf\"}\n\n"
            );
        }
    }

    #[tokio::test]
    async fn a_closed_stream_is_dropped_and_not_counted() {
        let ev = Events::default();
        let left = ev.subscribe(HEARTBEAT);
        let _b = ev.subscribe(HEARTBEAT);
        drop(left);
        assert_eq!(ev.count(), 1);
        ev.publish("k");
        assert_eq!(ev.count(), 1);
    }

    #[tokio::test]
    async fn a_client_too_far_behind_is_dropped() {
        let ev = Events::default();
        let _stuck = ev.subscribe(HEARTBEAT);
        for index in 0..=BACKLOG {
            ev.publish(&format!("k{index}"));
        }
        assert_eq!(ev.count(), 0);
    }

    #[tokio::test]
    async fn close_all_ends_the_streams() {
        let ev = Events::default();
        let mut stream = ev.subscribe(HEARTBEAT);
        ev.close_all();
        assert_eq!(text(&mut stream).await, hello_frame());
        assert_eq!(text(&mut stream).await, CONNECTED_FRAME);
        assert!(stream.next().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_stream_gets_a_heartbeat() {
        let ev = Events::default();
        let mut stream = ev.subscribe(Duration::from_secs(15));
        assert_eq!(text(&mut stream).await, hello_frame());
        assert_eq!(text(&mut stream).await, CONNECTED_FRAME);
        assert_eq!(text(&mut stream).await, HEARTBEAT_FRAME);
    }
}
