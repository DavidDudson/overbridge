//! What a redialled replay must not do a second time: ask the terminal something, ring it or set the clipboard.

const ENQ: u8 = 0x05;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const ESC: u8 = 0x1b;

/// `replay` without those; everything that draws or sets a mode stays.
pub(crate) fn quiet(replay: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(replay.len());
    let mut rest = replay;
    while !rest.is_empty() {
        let (piece, tail) = rest.split_at(piece_len(rest).min(rest.len()));
        // a string cut off by the replay's end finishes in live output: dropping its head would print the rest
        if (tail.is_empty() && unfinished(piece)) || !acts(piece) {
            out.extend_from_slice(piece);
        }
        rest = tail;
    }

    out
}

/// One escape sequence, one bell or enquiry, or the plain bytes up to the next of them.
fn piece_len(rest: &[u8]) -> usize {
    match rest {
        [ESC, b'[', body @ ..] => {
            let params = body
                .iter()
                .take_while(|byte| matches!(byte, 0x20..=0x3f))
                .count();
            let closed = matches!(body.get(params), Some(0x40..=0x7e));

            params.saturating_add(2).saturating_add(usize::from(closed))
        }
        [ESC, b']', ..] => string_len(rest, true),
        [ESC, b'P' | b'_' | b'^' | b'X', ..] => string_len(rest, false),
        [ESC, 0x20..=0x7e, ..] => 2,
        [BEL | ENQ | ESC, ..] => 1,
        _ => rest
            .iter()
            .position(|byte| matches!(*byte, ESC | BEL | ENQ))
            .unwrap_or(rest.len()),
    }
}

/// A control string runs to its terminator, or to the escape that cuts it off.
fn string_len(rest: &[u8], bell_ends: bool) -> usize {
    let end = rest
        .iter()
        .enumerate()
        .skip(2)
        .find(|(_, byte)| matches!(**byte, ESC | CAN | SUB) || (bell_ends && **byte == BEL));
    match end {
        Some((at, &ESC)) if rest.get(at.saturating_add(1)) == Some(&b'\\') => at.saturating_add(2),
        Some((at, &ESC)) => at,
        Some((at, _)) => at.saturating_add(1),
        None => rest.len(),
    }
}

fn unfinished(piece: &[u8]) -> bool {
    matches!(piece, [ESC, b']' | b'P' | b'_', ..])
        && !(piece.ends_with(&[BEL]) || piece.ends_with(b"\x1b\\"))
}

fn acts(piece: &[u8]) -> bool {
    match piece {
        [BEL | ENQ] | [ESC, b'Z'] => true,
        [ESC, b'[', body @ .., last] => csi_asks(body, *last),
        [ESC, b']', body @ ..] => osc_acts(body),
        // DECRQSS and XTGETTCAP
        [ESC, b'P', body @ ..] => {
            let mut named = body
                .iter()
                .skip_while(|byte| matches!(byte, b'0'..=b'9' | b';'));
            matches!(
                (named.next(), named.next()),
                (Some(b'$' | b'+'), Some(b'q'))
            )
        }
        // a kitty graphics query
        [ESC, b'_', b'G', body @ ..] => body
            .split(|byte| matches!(*byte, b',' | b';' | ESC))
            .any(|key| key == b"a=q"),
        _ => false,
    }
}

fn number(digits: &[u8]) -> Option<u16> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn csi_asks(body: &[u8], last: u8) -> bool {
    match (last, body) {
        // status reports; with `>` it turns a key option off instead
        (b'n', [b'>', ..]) => false,
        (b'n', _) | (b'c', [] | [b'0'..=b'9' | b'>' | b'=', ..]) | (b'q', [b'>', ..]) => true,
        (b'p', _) => body.ends_with(b"$"),
        (b'u', _) => body == b"?",
        // window reports
        (b't', _) => matches!(
            body.split(|byte| *byte == b';').next().and_then(number),
            Some(11 | 13..=16 | 18..=21)
        ),
        _ => false,
    }
}

/// A clipboard write, a notification or a colour query.
fn osc_acts(body: &[u8]) -> bool {
    let body = body
        .strip_suffix(b"\x07")
        .or_else(|| body.strip_suffix(b"\x1b\\"))
        .unwrap_or(body);
    let mut fields = body.split(|byte| *byte == b';');
    match fields.next().and_then(number) {
        Some(52 | 99 | 777) => true,
        // `9;4` draws progress; any other `9` notifies
        Some(9) => fields.next() != Some(b"4"),
        Some(4 | 5 | 10..=19) => fields.any(|field| field == b"?"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::quiet;

    #[rstest]
    #[case::bell("a\x07b\x05", "ab")]
    #[case::cursor_report("a\x1b[6nb\x1b[?6n", "ab")]
    #[case::device_attributes("\x1b[c\x1b[0c\x1b[>c\x1bZ", "")]
    #[case::mode_and_version("\x1b[?2004$p\x1b[>q\x1b[?u", "")]
    #[case::window_report("\x1b[14t\x1b[18t", "")]
    #[case::clipboard("a\x1b]52;c;aGk=\x07b\x1b]52;c;aGk=\x1b\\c", "abc")]
    #[case::colour_query("\x1b]11;?\x07\x1b]4;1;?\x1b\\", "")]
    #[case::termcap_query("\x1bP+q544e\x1b\\\x1bP$qm\x1b\\", "")]
    #[case::title_keeps_its_bell("\x1b]0;x\x07y", "\x1b]0;x\x07y")]
    #[case::colour_set("\x1b]11;#000\x07", "\x1b]11;#000\x07")]
    #[case::drawing(
        "\x1b[1;31mx\x1b[2J\x1b[?1049h\x1b[>4n\x1b[>1u\x1b[22;0t",
        "\x1b[1;31mx\x1b[2J\x1b[?1049h\x1b[>4n\x1b[>1u\x1b[22;0t"
    )]
    #[case::notification("\x1b]9;done\x07\x1b]99;;x\x07\x1b]777;notify;a;b\x07", "")]
    #[case::progress("\x1b]9;4;1;50\x07", "\x1b]9;4;1;50\x07")]
    #[case::graphics_query("\x1b_Gi=1,a=q;AAAA\x1b\\", "")]
    #[case::cut_off("x\x1b[6", "x\x1b[6")]
    #[case::cut_off_copy("x\x1b]52;c;aGVs", "x\x1b]52;c;aGVs")]
    fn drops_only_what_acts_again(#[case] replay: &str, #[case] want: &str) {
        assert_eq!(quiet(replay.as_bytes()), want.as_bytes());
    }
}
