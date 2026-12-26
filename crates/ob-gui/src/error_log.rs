//! The window's recent failures, which only the status bar's icon shows.

use std::collections::{BTreeSet, VecDeque};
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
    standing: BTreeSet<String>,
}

fn one_line(message: &str) -> String {
    let spaced: String = message
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    spaced.trim().to_owned()
}

impl ErrorLog {
    /// A failure that just happened; a repeat only moves to the newest place.
    pub(crate) fn push(&mut self, at: u64, message: &str) {
        let message = one_line(message);
        if self
            .faults
            .back()
            .is_none_or(|last| last.message != message)
        {
            log::warn!("{message}");
        }
        self.faults.retain(|fault| fault.message != message);
        self.faults.push_back(Fault { at, message });
        if self.faults.len() > KEPT {
            self.faults.pop_front();
        }
    }

    /// The failures that stand on this frame; one is listed when it starts to stand.
    pub(crate) fn stand(&mut self, at: u64, messages: &[String]) {
        let now: BTreeSet<String> = messages.iter().map(|message| one_line(message)).collect();
        let before = std::mem::replace(&mut self.standing, now);
        let new: Vec<String> = self.standing.difference(&before).cloned().collect();
        for message in &new {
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
    fn a_repeat_moves_its_time_and_a_failure_that_returns_is_listed_again() {
        let mut log = ErrorLog::default();
        let down = ["server: down\n".to_owned()];
        log.push(1, "refused");
        log.push(2, "refused");
        log.stand(3, &down);
        log.stand(4, &down);
        assert_eq!(listed(&log), [(3, "server: down"), (2, "refused")]);

        log.stand(5, &[]);
        log.push(6, "a\nb");
        log.stand(7, &down);
        assert_eq!(
            listed(&log),
            [(7, "server: down"), (6, "a b"), (2, "refused")]
        );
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
