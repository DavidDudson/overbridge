use pretty_assertions::assert_eq;
use rstest::rstest;

#[rstest]
#[case::plain("Handle it", "Handle it")]
#[case::heading("\n\n## Heading\nbody", "Heading")]
#[case::windows("first\r\nsecond", "first")]
#[case::long(&"x".repeat(100), &format!("{}...", "x".repeat(77)))]
fn a_gap_title_is_its_first_line(#[case] gap: &str, #[case] title: &str) {
    assert_eq!(super::close::gap_title(gap), title);
}

#[rstest]
#[case::plain("12", "[overbridge-gap-of: 12]")]
#[case::hash("#12", "[overbridge-gap-of: 12]")]
#[case::jira("eng-5", "[overbridge-gap-of: ENG-5]")]
fn a_gap_marker_names_its_item(#[case] id: &str, #[case] marker: &str) {
    assert_eq!(super::close::gap_marker(id), marker);
}
