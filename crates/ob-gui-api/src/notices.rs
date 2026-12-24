//! The stack of notices: what stays, what leaves and when. Times are what has passed since any fixed start.

use std::time::Duration;

use crate::metrics::motion;

/// How many notices show at once. Older ones are counted.
const SHOWN: usize = 3;

fn stays() -> Duration {
    Duration::from_millis(u64::from(motion::NOTICE_MS))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Stays until it is dismissed.
    NeedsYou,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub detail: String,
    /// The label of its button, such as "Go there".
    pub action: Option<String>,
    /// What it is about, such as a workspace; a newer notice about the same one replaces it.
    pub target: Option<String>,
}

#[derive(Debug, Clone, Copy)]
enum Clock {
    Stays,
    Leaves(Duration),
    /// Under the pointer, with this much left.
    Held(Duration),
}

#[derive(Debug, Clone)]
pub struct Posted {
    id: u64,
    notice: Notice,
    clock: Clock,
}

impl Posted {
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    #[must_use]
    pub const fn notice(&self) -> &Notice {
        &self.notice
    }
}

#[derive(Debug, Default)]
pub struct Notices {
    posted: Vec<Posted>,
    last_id: u64,
}

impl Notices {
    pub fn post(&mut self, now: Duration, notice: Notice) -> u64 {
        self.last_id = self.last_id.saturating_add(1);
        let clock = match notice.kind {
            NoticeKind::NeedsYou => Clock::Stays,
            NoticeKind::Done | NoticeKind::Failed => Clock::Leaves(now.saturating_add(stays())),
        };
        if let Some(target) = &notice.target {
            self.clear(target);
        }
        self.posted.push(Posted {
            id: self.last_id,
            notice,
            clock,
        });
        // A notice pushed out of view gets no hover end, so its hold ends here.
        let hidden = self.hidden();
        for posted in self.posted.iter_mut().take(hidden) {
            if let Clock::Held(left) = posted.clock {
                posted.clock = Clock::Leaves(now.saturating_add(left));
            }
        }
        self.last_id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.posted.retain(|posted| posted.id != id);
    }

    /// Drops the notice about `target`.
    pub fn clear(&mut self, target: &str) {
        self.posted
            .retain(|posted| posted.notice.target.as_deref() != Some(target));
    }

    /// Holds a notice while the pointer is on it, then gives it the time it had left.
    pub fn hover(&mut self, now: Duration, id: u64, over: bool) {
        let Some(posted) = self.posted.iter_mut().find(|posted| posted.id == id) else {
            return;
        };
        posted.clock = match (posted.clock, over) {
            (Clock::Leaves(at), true) => Clock::Held(at.saturating_sub(now)),
            (Clock::Held(left), false) => Clock::Leaves(now.saturating_add(left)),
            (clock, _) => clock,
        };
    }

    /// Drops what is due. True when something left.
    pub fn expire(&mut self, now: Duration) -> bool {
        let before = self.posted.len();
        self.posted
            .retain(|posted| !matches!(posted.clock, Clock::Leaves(at) if at <= now));
        self.posted.len() < before
    }

    /// When to call [`Self::expire`] next. `None` when nothing is leaving.
    #[must_use]
    pub fn next_expiry(&self) -> Option<Duration> {
        self.posted
            .iter()
            .filter_map(|posted| match posted.clock {
                Clock::Leaves(at) => Some(at),
                Clock::Stays | Clock::Held(_) => None,
            })
            .min()
    }

    /// The newest ones, oldest first.
    #[must_use]
    pub fn shown(&self) -> &[Posted] {
        self.posted.get(self.hidden()..).unwrap_or_default()
    }

    /// How many older ones are not shown.
    #[must_use]
    pub const fn hidden(&self) -> usize {
        self.posted.len().saturating_sub(SHOWN)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn notice(kind: NoticeKind, title: &str) -> Notice {
        Notice {
            kind,
            title: title.to_owned(),
            detail: String::new(),
            action: None,
            target: None,
        }
    }

    fn titles(notices: &Notices) -> Vec<&str> {
        notices
            .shown()
            .iter()
            .map(|posted| posted.notice().title.as_str())
            .collect()
    }

    const fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn done_and_failed_leave_after_eight_seconds_and_needs_you_stays() {
        let mut notices = Notices::default();
        notices.post(secs(0), notice(NoticeKind::NeedsYou, "input"));
        notices.post(secs(1), notice(NoticeKind::Done, "done"));
        notices.post(secs(2), notice(NoticeKind::Failed, "failed"));

        assert_eq!(notices.next_expiry(), Some(secs(9)));
        assert!(!notices.expire(secs(8)));
        assert!(notices.expire(secs(9)));
        assert_eq!(titles(&notices), ["input", "failed"]);
        assert!(notices.expire(secs(10)));
        assert_eq!(titles(&notices), ["input"]);
        assert_eq!(notices.next_expiry(), None);
    }

    #[test]
    fn a_notice_replaces_the_one_about_the_same_target_and_clear_drops_it() {
        let about = |title: &str, target: &str| Notice {
            target: Some(target.to_owned()),
            ..notice(NoticeKind::NeedsYou, title)
        };
        let mut notices = Notices::default();
        notices.post(secs(0), about("a asks", "a"));
        notices.post(secs(0), about("b asks", "b"));
        notices.post(secs(1), about("a finished", "a"));
        assert_eq!(titles(&notices), ["b asks", "a finished"]);

        notices.clear("a");
        assert_eq!(titles(&notices), ["b asks"]);
    }

    #[test]
    fn a_hovered_notice_waits_and_then_keeps_the_time_it_had_left() {
        let mut notices = Notices::default();
        let id = notices.post(secs(0), notice(NoticeKind::Done, "done"));

        notices.hover(secs(5), id, true);
        assert_eq!(notices.next_expiry(), None);
        assert!(!notices.expire(secs(60)));

        notices.hover(secs(60), id, false);
        assert_eq!(notices.next_expiry(), Some(secs(63)));
    }

    #[test]
    fn a_hovered_notice_pushed_out_of_view_starts_counting_again() {
        let mut notices = Notices::default();
        let id = notices.post(secs(0), notice(NoticeKind::Done, "done"));
        notices.hover(secs(5), id, true);

        for title in ["a", "b", "c"] {
            notices.post(secs(20), notice(NoticeKind::NeedsYou, title));
        }

        assert_eq!(notices.next_expiry(), Some(secs(23)));
    }

    #[test]
    fn the_newest_three_show_and_dismissing_brings_an_older_one_back() {
        let mut notices = Notices::default();
        let ids = ["a", "b", "c", "d"]
            .map(|title| notices.post(secs(0), notice(NoticeKind::NeedsYou, title)));

        assert_eq!(
            (titles(&notices), notices.hidden()),
            (vec!["b", "c", "d"], 1)
        );

        notices.dismiss(ids[3]);
        assert_eq!(
            (titles(&notices), notices.hidden()),
            (vec!["a", "b", "c"], 0)
        );
    }
}
