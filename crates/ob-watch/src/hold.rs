//! When a draft's conflicts and red CI wait, and when red CI is not the PR's (`src/ci-hold.ts`).

use std::collections::BTreeMap;

use ob_gh::parse_utc;
use serde::{Deserialize, Serialize};

const HOUR_MS: u64 = 3_600_000;

/// Whether a draft's conflicts, red CI and behind-base wait for someone to ask or push.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DraftHold {
    /// Act on them.
    Open,
    /// Wait.
    Held,
}

/// `Held` for a draft last pushed at least `hold_hours` ago, since fixing it would only start CI on work nobody is moving.
pub fn draft_hold_of(
    draft: bool,
    head_pushed_at: Option<&str>,
    now_ms: u64,
    hold_hours: i64,
) -> DraftHold {
    let held = draft
        .then_some(())
        .and_then(|()| u64::try_from(hold_hours).ok().filter(|hours| *hours > 0))
        .and_then(|hours| hours.checked_mul(HOUR_MS))
        .zip(head_pushed_at.and_then(parse_utc))
        .is_some_and(|(hold_ms, pushed)| {
            now_ms.checked_sub(pushed).is_some_and(|age| age >= hold_ms)
        });
    if held {
        DraftHold::Held
    } else {
        DraftHold::Open
    }
}

/// Whether every failing check is also red on the default branch, so no push to the PR fixes them; never for a cut-short check list.
#[must_use]
pub fn fails_only_with_main(failing: &[String], checks_cut: bool, main_failing: &[String]) -> bool {
    !checks_cut && !failing.is_empty() && failing.iter().all(|check| main_failing.contains(check))
}

/// The entry of `red` for `slug`, matched without case.
#[must_use]
pub fn main_break_of<'a, Item>(red: &'a BTreeMap<String, Item>, slug: &str) -> Option<&'a Item> {
    red.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(slug))
        .map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const NOW: u64 = 1_797_330_615_000; // 2026-12-15T10:30:15Z

    #[rstest]
    #[case::not_a_draft(false, Some("2026-12-01T00:00:00Z"), 24, DraftHold::Open)]
    #[case::pushed_long_ago(true, Some("2026-12-01T00:00:00Z"), 24, DraftHold::Held)]
    #[case::pushed_exactly_the_hold_ago(true, Some("2026-12-14T10:30:15Z"), 24, DraftHold::Held)]
    #[case::pushed_a_second_later(true, Some("2026-12-14T10:30:16Z"), 24, DraftHold::Open)]
    #[case::hold_off(true, Some("2026-01-01T00:00:00Z"), 0, DraftHold::Open)]
    #[case::negative_hold(true, Some("2026-01-01T00:00:00Z"), -5, DraftHold::Open)]
    #[case::no_push_time(true, None, 24, DraftHold::Open)]
    #[case::unreadable_push_time(true, Some("yesterday"), 24, DraftHold::Open)]
    #[case::pushed_in_the_future(true, Some("2027-01-01T00:00:00Z"), 24, DraftHold::Open)]
    fn draft_hold(
        #[case] draft: bool,
        #[case] pushed: Option<&str>,
        #[case] hours: i64,
        #[case] want: DraftHold,
    ) {
        assert_eq!(draft_hold_of(draft, pushed, NOW, hours), want);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|text| (*text).to_owned()).collect()
    }

    #[rstest]
    #[case::all_red_on_main(&["a", "b"], false, &["a", "b", "c"], true)]
    #[case::one_is_ours(&["a", "z"], false, &["a", "b"], false)]
    #[case::none_failing(&[], false, &["a"], false)]
    #[case::cut_short(&["a"], true, &["a"], false)]
    #[case::main_green(&["a"], false, &[], false)]
    fn only_with_main(
        #[case] failing: &[&str],
        #[case] cut: bool,
        #[case] main: &[&str],
        #[case] want: bool,
    ) {
        assert_eq!(
            fails_only_with_main(&names(failing), cut, &names(main)),
            want
        );
    }

    #[test]
    fn main_break_matches_without_case() {
        let red = BTreeMap::from([("Owner/Repo".to_owned(), 7)]);
        assert_eq!(main_break_of(&red, "owner/repo"), Some(&7));
        assert_eq!(main_break_of(&red, "owner/other"), None);
    }
}
