//! Token counts print as tokenText of src/context-stats.ts returns them.

use ob_checks::token_text;
use pretty_assertions::assert_eq;
use rstest::rstest;

#[rstest]
#[case(0, "0")]
#[case(850, "850")]
#[case(-5, "-5")]
#[case(1000, "1.0k")]
#[case(1250, "1.3k")]
#[case(1150, "1.1k")]
#[case(3400, "3.4k")]
#[case(9950, "9.9k")]
#[case(-1250, "-1.3k")]
#[case(-10_500, "-10k")]
#[case(10_500, "11k")]
#[case(12_500, "13k")]
#[case(999_999, "1000k")]
#[case(1_200_000, "1.2M")]
#[case(2_500_000, "2.5M")]
fn tokens_print_as_the_typescript_does(#[case] count: i64, #[case] text: &str) {
    assert_eq!(token_text(count), text);
}
