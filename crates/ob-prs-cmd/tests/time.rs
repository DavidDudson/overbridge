//! ISO times and ages as the lists draw them.

use ob_prs_cmd::{age, parse_iso_ms};
use pretty_assertions::assert_eq;
use rstest::rstest;

#[rstest]
#[case::epoch("1970-01-01T00:00:00Z", Some(0))]
#[case::a_day("1970-01-02T00:00:00Z", Some(86_400_000))]
#[case::fraction("1970-01-01T00:00:01.5Z", Some(1500))]
#[case::leap_day("2024-03-01T00:00:00Z", Some(1_709_251_200_000))]
#[case::modern("2026-12-10T12:00:00Z", Some(1_796_904_000_000))]
#[case::offset_form("2026-12-10T12:00:00+01:00", None)]
#[case::garbage("yesterday", None)]
fn reads_utc_times(#[case] text: &str, #[case] want: Option<i64>) {
    assert_eq!(parse_iso_ms(text), want);
}

#[rstest]
#[case::minutes("2026-12-10T11:55:00Z", "5m")]
#[case::hours("2026-12-10T09:00:00Z", "3h")]
#[case::days("2026-12-08T12:00:00Z", "2d")]
#[case::future("2026-12-11T12:00:00Z", "")]
#[case::unreadable("soon", "")]
fn names_an_age(#[case] then: &str, #[case] want: &str) {
    assert_eq!(age(then, 1_796_904_000_000), want);
}
