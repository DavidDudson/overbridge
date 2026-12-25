use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::status_bar::Server;
use crate::worker::Signal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ServerLink {
    state: Server,
    heard: Option<SystemTime>,
    retries: u32,
}

impl ServerLink {
    pub(crate) const fn new(state: Server) -> Self {
        Self {
            state,
            heard: None,
            retries: 0,
        }
    }

    pub(crate) const fn state(&self) -> Server {
        self.state
    }

    pub(crate) const fn down(&self) -> bool {
        matches!(self.state, Server::Disconnected)
    }

    pub(crate) fn apply(&mut self, signal: Signal, now: SystemTime) -> bool {
        match signal {
            Signal::Frame => {
                self.heard = Some(now);
                false
            }
            Signal::Opened => {
                let changed = self.state != Server::Connected;
                self.state = Server::Connected;
                self.heard = Some(now);
                self.retries = 0;
                changed
            }
            Signal::Closed => {
                match self.state {
                    Server::Disconnected => self.retries = self.retries.saturating_add(1),
                    Server::Connected => self.heard = Some(now),
                    Server::Connecting => {}
                }
                self.state = Server::Disconnected;
                true
            }
        }
    }

    pub(crate) fn explanation(&self, zone: &TimeZone) -> String {
        let heard = self
            .heard
            .and_then(|at| Timestamp::try_from(at).ok())
            .map(|at| {
                at.to_zoned_datetime(zone.clone())
                    .strftime("%H:%M")
                    .to_string()
            });

        heard.map_or_else(
            || "Agents keep running. No PR or CI states have been read yet.".to_owned(),
            |time| {
                format!(
                    "Agents keep running. PR and CI states below are from {time} and won't change until it's back."
                )
            },
        )
    }

    pub(crate) fn tries(&self) -> String {
        match self.retries {
            0 => "Not retried yet".to_owned(),
            1 => "Tried 1 time".to_owned(),
            count => format!("Tried {count} times"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use jiff::tz::TimeZone;
    use pretty_assertions::assert_eq;

    use super::ServerLink;
    use crate::status_bar::Server;
    use crate::worker::Signal;

    #[test]
    fn a_drop_is_down_at_once_and_each_failed_retry_counts() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        let mut link = ServerLink::new(Server::Connecting);
        link.apply(Signal::Opened, at(3_600));
        link.apply(Signal::Closed, at(75_480));
        assert_eq!(
            (link.down(), link.tries()),
            (true, "Not retried yet".to_owned())
        );

        link.apply(Signal::Closed, at(90_001));
        link.apply(Signal::Closed, at(90_002));
        assert_eq!(link.tries(), "Tried 2 times");
        assert_eq!(
            link.explanation(&TimeZone::UTC),
            "Agents keep running. PR and CI states below are from 20:58 and won't change until it's back."
        );

        link.apply(Signal::Opened, at(90_003));
        assert_eq!(
            (link.down(), link.tries()),
            (false, "Not retried yet".to_owned())
        );
    }

    #[test]
    fn a_server_never_reached_says_nothing_was_read() {
        let mut link = ServerLink::new(Server::Connecting);
        link.apply(Signal::Closed, UNIX_EPOCH);
        assert_eq!(
            link.explanation(&TimeZone::UTC),
            "Agents keep running. No PR or CI states have been read yet."
        );
    }
}
