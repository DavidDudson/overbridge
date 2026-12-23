//! Whether an unread inbox event brings a workspace back.

use ob_fs::inbox::WakeClass;
use ob_proto::state::IceboxReason;

/// Whether an event of `class` thaws a workspace iceboxed for `reason`.
#[must_use]
pub const fn thaws(reason: &IceboxReason, class: WakeClass) -> bool {
    match reason {
        // a person froze it, or a newer build did for a reason this one cannot judge
        IceboxReason::Frozen | IceboxReason::Unrecognized(_) => false,
        // its own checks finishing do not clear what it is blocked on
        IceboxReason::Blocked => matches!(class, WakeClass::Task),
        IceboxReason::Paused
        | IceboxReason::LocalReview
        | IceboxReason::CheckWait
        | IceboxReason::InboxWait => true,
    }
}

#[cfg(test)]
mod tests {
    use ob_fs::inbox::{WakeClass, wake_class};
    use ob_proto::state::IceboxReason;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::thaws;

    #[rstest]
    #[case::frozen(IceboxReason::Frozen, [false, false, false])]
    #[case::blocked(IceboxReason::Blocked, [false, true, false])]
    #[case::paused(IceboxReason::Paused, [true, true, false])]
    #[case::local_review(IceboxReason::LocalReview, [true, true, false])]
    #[case::check_wait(IceboxReason::CheckWait, [true, true, false])]
    #[case::inbox_wait(IceboxReason::InboxWait, [true, true, false])]
    #[case::newer(IceboxReason::Unrecognized("later".to_owned()), [false, false, false])]
    fn each_reason_thaws_for_its_events(#[case] reason: IceboxReason, #[case] expected: [bool; 3]) {
        let got = ["check-result", "ci-failure", "info"].map(|category| {
            wake_class(category).is_some_and(|class: WakeClass| thaws(&reason, class))
        });

        assert_eq!(got, expected);
    }
}
