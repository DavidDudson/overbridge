//! The push channel: `GET /events` is a Server-Sent Events stream of the view keys that changed.
//!
//! Every change gets the next sequence number (`seq`), sent as the frame's SSE `id`. A client that reconnects with
//! `Last-Event-ID` gets the frames it missed, or a `resync` frame and a `snapshot` (every key with the seq it last changed at)
//! when the gap is past what the hub keeps. A client new to the stream gets the snapshot alone. A subscriber that falls behind
//! is dropped, and the hub forgets what it kept, so that subscriber's reconnect always ends in a `resync`.

use std::collections::{BTreeMap, VecDeque};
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
const BACKLOG: usize = 512;

/// How many changes the hub keeps for a reconnecting client; a gap past this is a `resync`.
const RING: usize = 256;

/// One change as an SSE frame: `id` is its sequence number.
#[must_use]
pub fn changed_frame(seq: u64, key: &str) -> String {
    format!(
        "event: changed\nid: {seq}\ndata: {}\n\n",
        json!({ "key": key, "seq": seq })
    )
}

/// The snapshot frame: the current `seq` and, for each key, the seq it last changed at.
#[must_use]
pub fn snapshot_frame(seq: u64, keys: &BTreeMap<String, u64>) -> String {
    format!(
        "event: snapshot\nid: {seq}\ndata: {}\n\n",
        json!({ "seq": seq, "keys": keys })
    )
}

/// The frame that tells a client its view of the stream has a gap: drop what it holds and read again.
#[must_use]
pub fn resync_frame(seq: u64) -> String {
    format!(
        "event: resync\nid: {seq}\ndata: {}\n\n",
        json!({ "seq": seq })
    )
}

#[derive(Debug)]
struct Hub {
    seq: u64,
    /// The newest changes, oldest first, each with its seq.
    ring: VecDeque<(u64, Bytes)>,
    /// The seq each key last changed at.
    keys: BTreeMap<String, u64>,
    subscribers: Vec<mpsc::Sender<Bytes>>,
}

/// The subscribers of `/events`.
#[derive(Debug)]
pub struct Events {
    hub: Mutex<Hub>,
}

impl Default for Events {
    fn default() -> Self {
        Self::starting_at(0)
    }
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

impl Hub {
    /// Whether every change after `id` is still held (or `id` is current), so a client at `id` can be caught up.
    fn holds_after(&self, id: u64) -> bool {
        id == self.seq
            || (id < self.seq
                && self
                    .ring
                    .front()
                    .is_some_and(|(oldest, _)| *oldest <= id.saturating_add(1)))
    }

    /// The frames that bring a client at `last` up to date, in order.
    fn catch_up(&self, last: Option<u64>) -> Vec<Bytes> {
        match last {
            Some(id) if self.holds_after(id) => self
                .ring
                .iter()
                .filter(|(seq, _)| *seq > id)
                .map(|(_, frame)| frame.clone())
                .collect(),
            Some(_) => vec![
                Bytes::from(resync_frame(self.seq)),
                Bytes::from(snapshot_frame(self.seq, &self.keys)),
            ],
            None => vec![Bytes::from(snapshot_frame(self.seq, &self.keys))],
        }
    }
}

impl Events {
    /// A hub whose first change is `seq` + 1. The daemon starts it at the clock, so a client that remembers a seq from a
    /// previous daemon is behind the first one and gets a `resync`.
    #[must_use]
    pub const fn starting_at(seq: u64) -> Self {
        Self {
            hub: Mutex::new(Hub {
                seq,
                ring: VecDeque::new(),
                keys: BTreeMap::new(),
                subscribers: Vec::new(),
            }),
        }
    }

    /// A hub for a daemon: seqs start at the wall clock in microseconds (about 1.8e15, inside the 2^53 a JSON number holds).
    #[must_use]
    pub fn from_clock() -> Self {
        let micros = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_micros());

        Self::starting_at(u64::try_from(micros).unwrap_or(0))
    }

    /// Add a subscriber: its stream starts with the hello and connected frames, then what `last` (the client's
    /// `Last-Event-ID`) needs to catch up, and carries a heartbeat every `heartbeat`.
    pub fn subscribe(&self, heartbeat: Duration, last: Option<u64>) -> EventStream {
        let (tx, rx) = mpsc::channel(BACKLOG);
        if let Ok(mut hub) = self.hub.lock() {
            let mut first = vec![
                Bytes::from(hello_frame()),
                Bytes::from_static(CONNECTED_FRAME.as_bytes()),
            ];
            first.extend(hub.catch_up(last));
            // the channel holds more than the ring plus these, so a fresh subscriber is never full
            for frame in first {
                let _sent = tx.try_send(frame).is_ok();
            }
            hub.subscribers.push(tx.clone());
        }
        // weak, so the hub dropping its sender is what ends the stream, not this task
        let beat = tx.downgrade();
        tokio::spawn(beat_heartbeats(beat, heartbeat));
        EventStream { rx }
    }

    /// Send `key` changed to every subscriber under the next seq; one whose stream is closed is dropped, and one far behind is
    /// dropped and the hub forgets its ring, so a client that missed frames cannot be replayed a partial history.
    pub fn publish(&self, key: &str) {
        let Ok(mut hub) = self.hub.lock() else { return };
        hub.seq = hub.seq.saturating_add(1);
        let seq = hub.seq;
        hub.keys.insert(key.to_owned(), seq);
        let frame = Bytes::from(changed_frame(seq, key));
        hub.ring.push_back((seq, frame.clone()));
        if hub.ring.len() > RING {
            hub.ring.pop_front();
        }
        let mut lagged = false;
        hub.subscribers
            .retain(|tx| match tx.try_send(frame.clone()) {
                Ok(()) => true,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    lagged = true;
                    false
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            });
        if lagged {
            hub.ring.clear();
        }
    }

    /// The last seq handed out.
    #[must_use]
    pub fn seq(&self) -> u64 {
        self.hub.lock().map_or(0, |hub| hub.seq)
    }

    /// How many streams are open.
    #[must_use]
    pub fn count(&self) -> usize {
        self.hub.lock().map_or(0, |mut hub| {
            hub.subscribers.retain(|tx| !tx.is_closed());
            hub.subscribers.len()
        })
    }

    /// End every stream, so the connections holding them can finish.
    pub fn close_all(&self) {
        if let Ok(mut hub) = self.hub.lock() {
            hub.subscribers.clear();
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

    /// The hello and connected frames every stream starts with.
    async fn open(stream: &mut EventStream) {
        assert_eq!(text(stream).await, hello_frame());
        assert_eq!(text(stream).await, CONNECTED_FRAME);
    }

    /// Read every frame the stream holds now.
    fn drain(stream: &mut EventStream) {
        while stream.rx.try_recv().is_ok() {}
    }

    fn hub() -> Events {
        Events::starting_at(100)
    }

    #[test]
    fn frames_carry_their_seq_as_the_sse_id() {
        assert_eq!(
            changed_frame(7, "top:w1"),
            "event: changed\nid: 7\ndata: {\"key\":\"top:w1\",\"seq\":7}\n\n"
        );
        assert_eq!(
            changed_frame(7, "a\"b"),
            "event: changed\nid: 7\ndata: {\"key\":\"a\\\"b\",\"seq\":7}\n\n"
        );
        assert_eq!(
            resync_frame(9),
            "event: resync\nid: 9\ndata: {\"seq\":9}\n\n"
        );
    }

    #[tokio::test]
    async fn a_new_client_gets_a_snapshot_then_every_change_with_the_next_seq() {
        let ev = hub();
        ev.publish("perf");
        let (mut left, mut right) = (ev.subscribe(HEARTBEAT, None), ev.subscribe(HEARTBEAT, None));
        assert_eq!(ev.count(), 2);
        ev.publish("worklist");
        for stream in [&mut left, &mut right] {
            open(stream).await;
            assert_eq!(
                text(stream).await,
                "event: snapshot\nid: 101\ndata: {\"seq\":101,\"keys\":{\"perf\":101}}\n\n"
            );
            assert_eq!(
                text(stream).await,
                "event: changed\nid: 102\ndata: {\"key\":\"worklist\",\"seq\":102}\n\n"
            );
        }
    }

    #[tokio::test]
    async fn a_reconnecting_client_gets_only_what_it_missed() {
        let ev = hub();
        for key in ["a", "b", "c"] {
            ev.publish(key);
        }
        let mut stream = ev.subscribe(HEARTBEAT, Some(101));
        open(&mut stream).await;
        assert_eq!(text(&mut stream).await, changed_frame(102, "b"));
        assert_eq!(text(&mut stream).await, changed_frame(103, "c"));

        let mut current = ev.subscribe(HEARTBEAT, Some(103));
        open(&mut current).await;
        ev.publish("d");
        assert_eq!(text(&mut current).await, changed_frame(104, "d"));
    }

    #[tokio::test]
    async fn a_gap_past_the_ring_or_a_seq_from_another_daemon_is_a_resync() {
        let ev = hub();
        for index in 0..RING + 5 {
            ev.publish(&format!("k{}", index % 2));
        }
        let seq = ev.seq();
        let snapshot = "{\"seq\":361,\"keys\":{\"k0\":361,\"k1\":360}}";
        assert_eq!(seq, 100 + u64::try_from(RING).unwrap() + 5);
        for last in [100, 104, seq + 50, 5] {
            let mut stream = ev.subscribe(HEARTBEAT, Some(last));
            open(&mut stream).await;
            assert_eq!(text(&mut stream).await, resync_frame(seq), "last {last}");
            assert_eq!(
                text(&mut stream).await,
                format!("event: snapshot\nid: {seq}\ndata: {snapshot}\n\n"),
                "last {last}"
            );
        }
        let mut edge = ev.subscribe(HEARTBEAT, Some(seq - u64::try_from(RING).unwrap()));
        open(&mut edge).await;
        assert_eq!(
            text(&mut edge).await,
            changed_frame(seq - u64::try_from(RING).unwrap() + 1, "k1")
        );
    }

    #[tokio::test]
    async fn a_slow_client_is_dropped_and_its_reconnect_is_a_resync() {
        let ev = hub();
        let _stuck = ev.subscribe(HEARTBEAT, None);
        let mut other = ev.subscribe(HEARTBEAT, None);
        open(&mut other).await;
        assert_eq!(ev.count(), 2);
        for index in 0..BACKLOG {
            ev.publish(&format!("k{index}"));
            drain(&mut other);
        }
        assert_eq!(ev.count(), 1, "only the stuck one is dropped");
        let seq = ev.seq();

        let mut back = ev.subscribe(HEARTBEAT, Some(100));
        open(&mut back).await;
        assert_eq!(text(&mut back).await, resync_frame(seq));
    }

    #[tokio::test]
    async fn a_closed_stream_is_dropped_and_not_counted() {
        let ev = hub();
        let left = ev.subscribe(HEARTBEAT, None);
        let _b = ev.subscribe(HEARTBEAT, None);
        drop(left);
        assert_eq!(ev.count(), 1);
        ev.publish("k");
        assert_eq!(ev.count(), 1);
    }

    #[tokio::test]
    async fn close_all_ends_the_streams() {
        let ev = hub();
        let mut stream = ev.subscribe(HEARTBEAT, Some(100));
        ev.close_all();
        open(&mut stream).await;
        assert!(stream.next().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_stream_gets_a_heartbeat() {
        let ev = hub();
        let mut stream = ev.subscribe(Duration::from_secs(15), Some(100));
        open(&mut stream).await;
        assert_eq!(text(&mut stream).await, HEARTBEAT_FRAME);
    }
}
