//! A start that failed for a passing reason is tried again with backoff; one that keeps an item waiting is told once.

use crate::{Armada, Item, Status};

/// The longest a retry waits, in minutes.
const MAX_DELAY_MIN: u64 = 30;

/// Failed tries after which someone is told, though it goes on being retried.
const TELL_AFTER: u32 = 5;

/// Words of a start failure that will not pass on its own, whatever else it says.
const PERMANENT: [&str; 5] = [
    "http 401",
    "bad credentials",
    "http 403: resource not accessible",
    "permission denied",
    "repository not found",
];

/// Words of a start failure that may pass on its own.
const TRANSIENT: [&str; 20] = [
    "the server did not answer",
    "could not read from ",
    "rate limit",
    "could not resolve host",
    "name resolution",
    "connection reset",
    "connection refused",
    "timed out",
    "tls handshake",
    "http 500",
    "http 502",
    "http 503",
    "http 504",
    "returned error: 5",
    "error connecting to",
    "i/o timeout",
    "hung up",
    "early eof",
    "network is unreachable",
    NO_SESSION,
];

/// The words of a start refused because nothing could run its agent.
const NO_SESSION: &str = "no server to start its agent on";

/// An item that keeps others waiting and that nobody was told of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stuck {
    pub key: String,
    pub body: String,
}

fn transient(why: &str) -> bool {
    let lower = why.to_ascii_lowercase();

    let says = |marks: &[&str]| marks.iter().any(|mark| lower.contains(mark));

    !says(&PERMANENT) && says(&TRANSIENT)
}

/// Record that `item` could not be started at `now_ms`: a passing failure leaves it pending until its backoff
/// ends, any other stalls it.
pub fn start_failed(item: &mut Item, why: &str, now_ms: u64) {
    if !transient(why) {
        item.status = Status::Stalled;
        item.retry_at = None;
        item.merged_into = None;
        item.why = Some(format!("start failed: {why}"));

        return;
    }
    item.tries = item.tries.saturating_add(1);
    // a server can start at any time, and a try costs nothing, so it does not back off
    let minutes = if why.contains(NO_SESSION) {
        1
    } else {
        1_u64
            .checked_shl(item.tries.saturating_sub(1))
            .map_or(MAX_DELAY_MIN, |doubled| doubled.min(MAX_DELAY_MIN))
    };

    item.retry_at = Some(now_ms.saturating_add(minutes.saturating_mul(60_000)));
    item.why = Some(format!(
        "start failed (try {}), next in {minutes}m or later: {why}",
        item.tries
    ));
}

/// The unlanded items that wait on `key`, directly or through others.
fn waiting_on<'armada>(armada: &'armada Armada, key: &str) -> Vec<&'armada str> {
    let mut found: Vec<&Item> = Vec::new();
    let mut at = 0;
    let mut next = Some(key.to_owned());

    while let Some(blocker) = next {
        for item in &armada.items {
            let waits = !item.status.landed() && item.after.contains(&blocker);

            if waits && !found.iter().any(|seen| std::ptr::eq(*seen, item)) {
                found.push(item);
            }
        }
        next = found.get(at).map(|item| item.key());
        at = at.saturating_add(1);
    }

    found.iter().map(|item| item.id.as_str()).collect()
}

/// The stuck items to tell of now, marked as told. One whose state changes, or that gets unstuck, is told of again.
pub fn stuck(armada: &mut Armada) -> Vec<Stuck> {
    let is_stuck = |item: &Item| match item.status {
        Status::Stalled => true,
        Status::Pending => item.tries >= TELL_AFTER,
        Status::Running | Status::PrOpen | Status::Merged | Status::Dropped => false,
    };
    let found: Vec<Stuck> = armada
        .items
        .iter()
        .filter(|item| is_stuck(item) && item.told != Some(item.status))
        .filter_map(|item| {
            let key = item.key();
            let waiting = waiting_on(armada, &key);

            // a change that never landed is told of even when nothing waits on it
            if waiting.is_empty() && item.merged_into.is_none() {
                return None;
            }
            let (name, count) = (&armada.name, waiting.len());
            let next = if item.status == Status::Stalled {
                format!("It needs you: fix it, then `overbridge armada retry {name} {key}`.")
            } else {
                "It is still being retried.".to_owned()
            };
            let why = item.why.as_deref().unwrap_or("no reason recorded");
            let others = if waiting.is_empty() {
                String::new()
            } else {
                format!(" and {count} item(s) wait on it ({})", waiting.join(", "))
            };
            let body =
                format!("Armada {name}: {key} is stuck{others}. {why}. {next} Tell the user.");

            Some(Stuck { key, body })
        })
        .collect();

    for item in &mut armada.items {
        let told_now = found.iter().any(|stuck| stuck.key == item.key());

        item.told = if told_now {
            Some(item.status)
        } else {
            item.told.filter(|_| is_stuck(item))
        };
    }

    found
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::Mode;
    use crate::testing::{armada, put};

    #[rstest]
    #[case::read_failure(
        "app#1: could not read from github: HTTP 502",
        Status::Pending,
        Some(61_000)
    )]
    #[case::rate_limit("API rate limit exceeded", Status::Pending, Some(61_000))]
    #[case::child_timeout("overbridge timed out after 600s", Status::Pending, Some(61_000))]
    #[case::network("The requested URL returned error: 500", Status::Pending, Some(61_000))]
    #[case::bad_token(
        "1: could not read from github: HTTP 401: Bad credentials",
        Status::Stalled,
        None
    )]
    #[case::ssh_refused(
        "Permission denied (publickey). Could not read from remote repository.",
        Status::Stalled,
        None
    )]
    #[case::server_down(
        "could not start w1's agent: the server did not answer",
        Status::Pending,
        Some(61_000)
    )]
    #[case::no_session("no server to start its agent on", Status::Pending, Some(61_000))]
    #[case::not_found("1: not found in github", Status::Stalled, None)]
    #[case::claimed("claimed by workspace w2", Status::Stalled, None)]
    fn only_a_passing_failure_is_retried(
        #[case] why: &str,
        #[case] status: Status,
        #[case] retry_at: Option<u64>,
    ) {
        let mut item = Item::default();

        start_failed(&mut item, why, 1000);

        assert_eq!((item.status, item.retry_at), (status, retry_at));
    }

    #[test]
    fn a_missing_session_is_tried_again_every_minute() {
        let mut item = Item::default();

        for _ in 0..4 {
            start_failed(&mut item, "no server to start its agent on", 0);
        }

        assert_eq!(item.retry_at, Some(60_000));
    }

    #[test]
    fn the_backoff_doubles_up_to_half_an_hour() {
        let mut item = Item::default();
        let waits: Vec<u64> = (0..7)
            .map(|_| {
                start_failed(&mut item, "rate limit", 0);
                item.retry_at.unwrap_or_default() / 60_000
            })
            .collect();

        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn a_stalled_blocker_is_told_once_with_its_whole_chain() {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &["1"]), ("3", &["2"])]);

        put(&mut fleet, "1", Status::Stalled);
        let first: Vec<String> = stuck(&mut fleet).into_iter().map(|one| one.body).collect();

        assert_eq!(
            first,
            [
                "Armada fleet: app#1 is stuck and 2 item(s) wait on it (2, 3). no reason recorded. It needs you: fix it, then `overbridge armada retry fleet app#1`. Tell the user."
            ]
        );
        assert_eq!(stuck(&mut fleet), []);
    }

    #[test]
    fn an_item_that_stalls_after_being_retried_is_told_again() {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &["1"])]);

        if let Some(item) = fleet.item_mut("app#1") {
            item.tries = TELL_AFTER;
        }
        assert_eq!(stuck(&mut fleet).len(), 1);
        if let Some(item) = fleet.item_mut("app#1") {
            start_failed(item, "claimed by workspace w2", 0);
        }

        assert_eq!(stuck(&mut fleet).len(), 1);
    }

    #[rstest]
    #[case::early_tries(4, &["2"], 0)]
    #[case::many_tries(5, &["2"], 1)]
    #[case::nothing_waits(9, &[], 0)]
    fn a_retried_item_is_told_of_after_many_tries_if_it_blocks(
        #[case] tries: u32,
        #[case] dependents: &[&str],
        #[case] told: usize,
    ) {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &[])]);

        for id in dependents {
            if let Some(item) = fleet.item_mut(&format!("app#{id}")) {
                item.after = vec!["app#1".to_owned()];
            }
        }
        if let Some(item) = fleet.item_mut("app#1") {
            item.tries = tries;
        }

        assert_eq!(stuck(&mut fleet).len(), told);
    }
}
