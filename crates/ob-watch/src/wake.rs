//! Whether an unread inbox event brings a workspace back.

use ob_fs::inbox::{Waiting, WakeClass};
use ob_proto::state::{IceboxReason, Iceboxed};
use ob_time::parse_utc;

/// Whether an event of `class` thaws a workspace iceboxed for `reason`.
#[must_use]
pub const fn thaws(reason: &IceboxReason, class: WakeClass) -> bool {
    match reason {
        // a person froze it, or a newer build did for a reason this one cannot judge
        // only the armada's resume thaws an armada-paused one
        IceboxReason::Frozen | IceboxReason::ArmadaPaused | IceboxReason::Unrecognized(_) => false,
        // its own checks finishing do not clear what it is blocked on
        IceboxReason::Blocked => matches!(class, WakeClass::Task),
        IceboxReason::Paused
        | IceboxReason::LocalReview
        | IceboxReason::CheckWait
        | IceboxReason::InboxWait => true,
    }
}

/// Whether an event in `waiting` thaws the workspace iceboxed as `ice`. A block, pause or review ignores what was
/// already unread when it began; a wait for checks or the inbox takes it.
#[must_use]
pub fn thaws_any(ice: &Iceboxed, waiting: &[Waiting]) -> bool {
    let reason = ice.reason();
    let since = match reason {
        IceboxReason::Blocked | IceboxReason::Paused | IceboxReason::LocalReview => {
            parse_utc(&ice.since).unwrap_or(0)
        }
        IceboxReason::Frozen
        | IceboxReason::ArmadaPaused
        | IceboxReason::CheckWait
        | IceboxReason::InboxWait
        | IceboxReason::Unrecognized(_) => 0,
    };

    waiting
        .iter()
        .any(|event| event.at_ms >= since && thaws(&reason, event.class))
}

/// Whether the inbox of a workspace calls for a wake.
///
/// An iceboxed one needs an event that thaws it. Any other needs a recent event, which may have no agent left to read
/// it; `restartable` says a session nothing can wake may be restarted now.
#[must_use]
pub fn calls_for_wake(
    ice: Option<&Iceboxed>,
    waiting: &[Waiting],
    now_ms: u64,
    restartable: bool,
) -> bool {
    ice.map_or_else(
        || waiting.iter().any(|event| event.is_recent(now_ms)) || restartable,
        |ice| thaws_any(ice, waiting),
    )
}

#[cfg(test)]
mod tests {
    use ob_fs::inbox::{Waiting, WakeClass, wake_class};
    use ob_proto::state::{IceboxReason, Iceboxed};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{calls_for_wake, thaws};

    #[rstest]
    #[case::frozen(IceboxReason::Frozen, [false, false, false])]
    #[case::blocked(IceboxReason::Blocked, [false, true, false])]
    #[case::paused(IceboxReason::Paused, [true, true, false])]
    #[case::local_review(IceboxReason::LocalReview, [true, true, false])]
    #[case::check_wait(IceboxReason::CheckWait, [true, true, false])]
    #[case::inbox_wait(IceboxReason::InboxWait, [true, true, false])]
    #[case::armada_paused(IceboxReason::ArmadaPaused, [false, false, false])]
    #[case::newer(IceboxReason::Unrecognized("later".to_owned()), [false, false, false])]
    fn each_reason_thaws_for_its_events(#[case] reason: IceboxReason, #[case] expected: [bool; 3]) {
        let got = ["check-result", "ci-failure", "info"].map(|category| {
            wake_class(category).is_some_and(|class: WakeClass| thaws(&reason, class))
        });

        assert_eq!(got, expected);
    }

    #[rstest]
    // since is 1000 ms after the epoch
    #[case::older_than_a_block(Some("blocked"), 999, false, false)]
    #[case::newer_than_a_block(Some("blocked"), 1001, false, true)]
    #[case::unread_before_a_wait(Some("inbox-wait"), 999, false, true)]
    #[case::frozen(Some("frozen"), 1001, false, false)]
    #[case::awake_recent(None, 999, false, true)]
    #[case::awake_old(None, 0, false, false)]
    #[case::awake_old_and_restartable(None, 0, true, true)]
    fn the_inbox_calls_for_a_wake(
        #[case] reason: Option<&str>,
        #[case] at_ms: u64,
        #[case] restartable: bool,
        #[case] expected: bool,
    ) {
        let ice: Option<Iceboxed> = reason.map(|reason| {
            serde_json::from_value(serde_json::json!({
                "since": "1970-01-01T00:00:01.000Z", "reason": reason
            }))
            .expect("an icebox mark")
        });
        let waiting = [Waiting {
            class: WakeClass::Task,
            unblock: false,
            fresh: false,
            at_ms,
        }];
        // old enough that only the stranded session can call
        let now = if at_ms == 0 { 100_000_000 } else { 2000 };

        assert_eq!(
            calls_for_wake(ice.as_ref(), &waiting, now, restartable),
            expected
        );
    }
}
