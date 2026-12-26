//! The window's recent failures, which only the status bar's icon shows.

use std::collections::VecDeque;
use std::time::Duration;

/// The most failures kept.
const KEPT: usize = 50;
/// The most failures the tooltip lists, newest first.
const LISTED: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fault {
    /// Epoch ms.
    pub(crate) at: u64,
    pub(crate) message: String,
}

#[derive(Debug, Default)]
pub(crate) struct ErrorLog {
    faults: VecDeque<Fault>,
}

impl ErrorLog {
    /// A failure that just happened; a repeat of the newest only moves its time.
    pub(crate) fn push(&mut self, at: u64, message: &str) {
        let message: String = message.chars().filter(|ch| !ch.is_control()).collect();
        if self
            .faults
            .back()
            .is_some_and(|last| last.message == message)
        {
            self.faults.pop_back();
        } else {
            log::warn!("{message}");
        }
        self.faults.push_back(Fault { at, message });
        if self.faults.len() > KEPT {
            self.faults.pop_front();
        }
    }

    /// A failure that still stands, found on each frame: listed once.
    pub(crate) fn standing(&mut self, at: u64, message: &str) {
        if !self.faults.iter().any(|fault| fault.message == message) {
            self.push(at, message);
        }
    }

    pub(crate) fn newest(&self) -> impl Iterator<Item = &Fault> {
        self.faults.iter().rev().take(LISTED)
    }
}

/// The tooltip over the status bar's error icon.
pub(crate) fn tip(faults: &[Fault], now: u64, spelled: impl Fn(Duration) -> String) -> String {
    faults
        .iter()
        .map(|fault| {
            let age = Duration::from_millis(now.saturating_sub(fault.at));
            format!("{} ago  {}", spelled(age), fault.message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{ErrorLog, KEPT, tip};

    fn listed(log: &ErrorLog) -> Vec<(u64, &str)> {
        log.newest()
            .map(|fault| (fault.at, fault.message.as_str()))
            .collect()
    }

    #[test]
    fn a_repeat_moves_its_time_and_a_standing_failure_is_listed_once() {
        let mut log = ErrorLog::default();
        log.push(1, "refused");
        log.push(2, "refused");
        log.standing(3, "server: down\n");
        log.standing(4, "server: down");
        log.standing(5, "refused");

        assert_eq!(listed(&log), [(3, "server: down"), (2, "refused")]);
    }

    #[test]
    fn only_the_newest_are_kept_and_listed() {
        let mut log = ErrorLog::default();
        for at in 0..=KEPT {
            log.push(u64::try_from(at).unwrap_or_default(), &format!("e{at}"));
        }

        assert_eq!((log.faults.len(), log.newest().count()), (50, 10));
        assert_eq!(listed(&log).first(), Some(&(50, "e50")));
    }

    #[test]
    fn the_tip_says_how_old_each_failure_is() {
        let mut log = ErrorLog::default();
        log.push(1000, "first");
        log.push(4000, "second");
        let faults: Vec<_> = log.newest().cloned().collect();

        assert_eq!(
            tip(&faults, 6000, |age| format!("{}s", age.as_secs())),
            "2s ago  second\n5s ago  first"
        );
    }
}
