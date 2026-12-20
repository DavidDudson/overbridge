//! What a stream of frames means to a frontend, and where to resume it.

use ob_proto::gui::{Changed, Hello, Resync, Snapshot};

use crate::frame::{Frame, OVERFLOW};

/// What a frontend does about a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The first frame of a stream: the daemon's schema version (see `ob_proto::gui::compat`).
    Hello(u32),
    /// Read the view `key` again.
    Changed(String),
    /// Read every view again: the client is new, or missed changes the daemon no longer holds.
    Reload,
}

/// The resume state of one frontend, kept across reconnects.
#[derive(Debug, Clone, Copy, Default)]
pub struct Feed {
    /// The seq of the last frame applied.
    last: Option<u64>,
    /// A `resync` came and its `snapshot` has not: a reconnect now must not resume from `last`.
    awaiting_snapshot: bool,
}

impl Feed {
    /// A feed that has seen nothing, so the daemon sends it a snapshot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The `Last-Event-ID` to send when connecting. None after a `resync` whose snapshot was lost with the connection, so the
    /// daemon sends a new one instead of resuming from a seq that is already current.
    #[must_use]
    pub const fn resume_id(&self) -> Option<u64> {
        if self.awaiting_snapshot {
            None
        } else {
            self.last
        }
    }

    /// Apply one frame. A frame this build does not know, or cannot read, or a change already seen, gives nothing.
    pub fn apply(&mut self, frame: &Frame) -> Option<Update> {
        match frame.event.as_str() {
            "hello" => serde_json::from_str::<Hello>(&frame.data)
                .ok()
                .map(|hello| Update::Hello(hello.schema_version)),
            "changed" => self.changed(frame),
            OVERFLOW => Some(Update::Reload),
            "resync" => {
                let resync: Resync = serde_json::from_str(&frame.data).ok()?;
                self.last = Some(resync.seq);
                self.awaiting_snapshot = true;

                None
            }
            "snapshot" => {
                let snapshot: Snapshot = serde_json::from_str(&frame.data).ok()?;
                self.last = Some(snapshot.seq);
                self.awaiting_snapshot = false;

                Some(Update::Reload)
            }
            _ => None,
        }
    }

    fn changed(&mut self, frame: &Frame) -> Option<Update> {
        let changed: Changed = serde_json::from_str(&frame.data).ok()?;
        let seen = changed.seq.or(frame.id);
        if seen.is_some_and(|seq| self.last.is_some_and(|last| seq <= last)) {
            return None;
        }
        self.last = seen.or(self.last);

        Some(Update::Changed(changed.key))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn frame(event: &str, data: &str) -> Frame {
        Frame {
            event: event.to_owned(),
            id: None,
            data: data.to_owned(),
        }
    }

    fn changed(key: &str, seq: u64) -> Frame {
        frame("changed", &format!("{{\"key\":\"{key}\",\"seq\":{seq}}}"))
    }

    #[test]
    fn a_snapshot_reloads_and_changes_after_it_name_their_view() {
        let mut feed = Feed::new();

        assert_eq!(feed.resume_id(), None);
        assert_eq!(
            feed.apply(&frame("hello", "{\"schemaVersion\":1}")),
            Some(Update::Hello(1))
        );
        assert_eq!(
            feed.apply(&frame("snapshot", "{\"seq\":10,\"keys\":{\"perf\":9}}")),
            Some(Update::Reload)
        );
        assert_eq!(
            feed.apply(&changed("top:w1", 11)),
            Some(Update::Changed("top:w1".to_owned()))
        );
        assert_eq!(feed.resume_id(), Some(11));
    }

    #[test]
    fn a_change_already_seen_is_ignored() {
        let mut feed = Feed::new();
        feed.apply(&changed("a", 5));

        assert_eq!(feed.apply(&changed("a", 5)), None);
        assert_eq!(feed.apply(&changed("b", 4)), None);
        assert_eq!(
            feed.apply(&changed("b", 6)),
            Some(Update::Changed("b".to_owned()))
        );
    }

    #[test]
    fn a_resync_lost_before_its_snapshot_resumes_from_nothing() {
        let mut feed = Feed::new();
        feed.apply(&changed("a", 5));

        assert_eq!(feed.apply(&frame("resync", "{\"seq\":90}")), None);
        assert_eq!(feed.resume_id(), None, "the snapshot has not come");
        assert_eq!(
            feed.apply(&frame("snapshot", "{\"seq\":90,\"keys\":{}}")),
            Some(Update::Reload)
        );
        assert_eq!(feed.resume_id(), Some(90));
    }

    #[test]
    fn a_dropped_frame_reloads_every_view() {
        let mut feed = Feed::new();
        feed.apply(&changed("a", 5));

        assert_eq!(feed.apply(&frame(OVERFLOW, "")), Some(Update::Reload));
        assert_eq!(feed.resume_id(), Some(5));
    }

    #[test]
    fn what_cannot_be_read_gives_nothing() {
        let mut feed = Feed::new();

        assert_eq!(feed.apply(&frame("changed", "nope")), None);
        assert_eq!(feed.apply(&frame("future", "{}")), None);
        assert_eq!(feed.apply(&frame("snapshot", "{\"seq\":\"x\"}")), None);
        assert_eq!(feed.resume_id(), None);
    }

    #[test]
    fn a_daemon_without_seq_still_names_the_view() {
        let mut feed = Feed::new();

        assert_eq!(
            feed.apply(&frame("changed", "{\"key\":\"worklist\"}")),
            Some(Update::Changed("worklist".to_owned()))
        );
        assert_eq!(feed.resume_id(), None);
    }
}
