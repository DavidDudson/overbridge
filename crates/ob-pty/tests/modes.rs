//! The mode tracker: what a reattaching client is told after the scrollback ring has wrapped.

use ob_pty::Modes;
use pretty_assertions::assert_eq;
use rstest::rstest;

const DEFAULT: &str = "\x1b[?1l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?2004l\x1b[<32u\x1b[=0;1u";

fn restored(chunks: &[&[u8]]) -> String {
    let mut modes = Modes::default();
    for chunk in chunks {
        modes.feed(chunk);
    }

    String::from_utf8_lossy(&modes.restore()).into_owned()
}

#[test]
fn nothing_seen_restores_the_defaults() {
    assert_eq!(restored(&[b"plain \x1b[31mred\x1b[0m text"]), DEFAULT);
}

#[rstest]
#[case::bracketed_paste(&[b"\x1b[?2004h".as_slice()], "\x1b[?2004l", "\x1b[?2004h")]
#[case::sgr_mouse_with_drag(&[b"\x1b[?1002;1006h".as_slice()], "\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l", "\x1b[?1002h\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006h")]
#[case::mouse_switched_off_again(&[b"\x1b[?1000h".as_slice(), b"\x1b[?1000l".as_slice()], "", "")]
#[case::split_across_chunks(&[b"hi\x1b[?20".as_slice(), b"04h".as_slice()], "\x1b[?2004l", "\x1b[?2004h")]
#[case::hidden_cursor(&[b"\x1b[?25l".as_slice()], "\x1b[?25h", "\x1b[?25l")]
#[case::unknown_private_mode(&[b"\x1b[?9999h\x1b[?2004;9999h".as_slice()], "\x1b[?2004l", "\x1b[?2004h")]
#[case::list_longer_than_a_short_cap(&[b"\x1b[?1000;1002;1003;1004;1005;1006;1015;1016;2004h".as_slice()], "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?2004l", "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1004h\x1b[?1005h\x1b[?1006h\x1b[?1015h\x1b[?1016h\x1b[?2004h")]
#[case::cancelled_sequence(&[b"\x1b[?20\x18".as_slice(), b"04h".as_slice()], "", "")]
#[case::full_reset(&[b"\x1b[?2004h\x1b[>7u\x1bc".as_slice()], "", "")]
fn private_modes(#[case] chunks: &[&[u8]], #[case] from: &str, #[case] to: &str) {
    let mut expected = DEFAULT.to_owned();
    // each case names the stretch of the defaults it changes; the same stretch may span several modes
    if !from.is_empty() {
        expected = expected.replacen(from, to, 1);
    }

    assert_eq!(restored(chunks), expected);
}

#[test]
fn a_ring_that_ends_inside_a_sequence_gets_a_cancel_before_the_tail() {
    assert_eq!(restored(&[b"text\x1b[?20"]), format!("\x18{DEFAULT}"));
}

#[rstest]
#[case::push(&[b"\x1b[>11u".as_slice()], "\x1b[<32u\x1b[=0;1u\x1b[>11u")]
#[case::set_the_base(&[b"\x1b[=5;1u".as_slice()], "\x1b[<32u\x1b[=5;1u")]
#[case::or_into_the_top(&[b"\x1b[>1u\x1b[=4;2u".as_slice()], "\x1b[<32u\x1b[=0;1u\x1b[>5u")]
#[case::clear_bits_in_the_top(&[b"\x1b[>7u\x1b[=2;3u".as_slice()], "\x1b[<32u\x1b[=0;1u\x1b[>5u")]
#[case::pop_back_to_the_base(&[b"\x1b[=5;1u\x1b[>3u\x1b[<u".as_slice()], "\x1b[<32u\x1b[=5;1u")]
#[case::pop_more_than_pushed(&[b"\x1b[>3u\x1b[<9u".as_slice()], "\x1b[<32u\x1b[=0;1u")]
#[case::query_changes_nothing(&[b"\x1b[?u".as_slice()], "\x1b[<32u\x1b[=0;1u")]
fn kitty_keyboard(#[case] chunks: &[&[u8]], #[case] tail: &str) {
    let all = restored(chunks);
    let kitty = all
        .split_once("\x1b[<32u")
        .map(|(_, rest)| format!("\x1b[<32u{rest}"));

    assert_eq!(kitty.as_deref(), Some(tail));
}
