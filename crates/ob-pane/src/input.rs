pub use ob_termtext::Input;
use ob_termtext::{Chunk, Paste};

const SEQUENCES: [(&str, &str); 7] = [
    ("\u{1b}[A", "up"),
    ("\u{1b}[B", "down"),
    ("\u{1b}[C", "right"),
    ("\u{1b}[D", "left"),
    ("\u{1b}[Z", "shift-tab"),
    ("\u{1b}OA", "up"),
    ("\u{1b}OB", "down"),
];

const fn single(letter: char) -> Option<&'static str> {
    match letter {
        '\r' | '\n' => Some("enter"),
        '\t' => Some("tab"),
        '\u{3}' => Some("ctrl-c"),
        '\u{1b}' => Some("escape"),
        _ => None,
    }
}

/// An SGR mouse report at the start of `rest`: its length, and the click when it is a plain left press (no wheel,
/// motion or other-button bits).
fn mouse(rest: &str) -> Option<(usize, Option<Input>)> {
    let body = rest.strip_prefix("\u{1b}[<")?;
    let end = body.find(['M', 'm'])?;
    let fields: Vec<usize> = body
        .get(..end)?
        .split(';')
        .map(|field| {
            if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
                None
            } else {
                field.parse().ok()
            }
        })
        .collect::<Option<_>>()?;
    let [button, col, row] = fields.as_slice() else {
        return None;
    };
    let length = "\u{1b}[<".len().saturating_add(end).saturating_add(1);
    let pressed = body.get(end..)?.starts_with('M');
    let buttons_besides_shift_meta_ctrl: usize = !(4_usize | 8 | 16);
    let plain_left = button & buttons_besides_shift_meta_ctrl == 0;
    let click = (pressed && plain_left).then(|| Input::Click {
        col: col.saturating_sub(1),
        row: row.saturating_sub(1),
    });

    Some((length, click))
}

/// None when `rest` is not a control sequence.
fn csi(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix("\u{1b}[")?;
    let params = body
        .bytes()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b';' | b'?'))
        .count();
    let after = body.get(params..)?;
    let inter = after
        .bytes()
        .take_while(|byte| (b' '..=b'/').contains(byte))
        .count();
    let last = after.get(inter..)?.bytes().next()?;

    (b'@'..=b'~').contains(&last).then(|| {
        "\u{1b}["
            .len()
            .saturating_add(params)
            .saturating_add(inter)
            .saturating_add(1)
    })
}

/// Wheel turns and mouse movement are dropped; unknown escape sequences are skipped whole.
#[must_use]
pub fn decode(data: &str) -> Vec<Input> {
    let mut out = Vec::new();
    let mut rest = data;

    while !rest.is_empty() {
        if let Some((length, click)) = mouse(rest) {
            out.extend(click);
            rest = rest.get(length..).unwrap_or_default();

            continue;
        }

        if let Some((sequence, name)) = SEQUENCES.iter().find(|(text, _)| rest.starts_with(text)) {
            out.push(Input::Key((*name).to_owned()));
            rest = rest.get(sequence.len()..).unwrap_or_default();

            continue;
        }

        if rest.starts_with('\u{1b}') && rest.len() > 1 {
            rest = rest.get(csi(rest).unwrap_or(1)..).unwrap_or_default();

            continue;
        }

        let Some(letter) = rest.chars().next() else {
            break;
        };

        out.push(Input::Key(
            single(letter).map_or_else(|| letter.to_string(), str::to_owned),
        ));
        rest = rest.get(letter.len_utf8()..).unwrap_or_default();
    }

    out
}

/// The keys of one read from a terminal in bracketed paste mode: pasted blocks are dropped whole.
#[must_use]
pub fn decode_typed(paste: &Paste, bytes: &[u8]) -> (Vec<Input>, Paste) {
    let (chunks, next) = paste.feed(bytes);
    let inputs = chunks
        .iter()
        .filter_map(|chunk| match chunk {
            Chunk::Keys(typed) => Some(decode(&String::from_utf8_lossy(typed))),
            Chunk::Paste(_) => None,
        })
        .flatten()
        .collect();

    (inputs, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn keys(words: &[&str]) -> Vec<Input> {
        words
            .iter()
            .map(|word| Input::Key((*word).to_owned()))
            .collect()
    }

    #[test]
    fn named_keys_and_typed_characters() {
        assert_eq!(
            decode("j\u{1b}[A\r\u{1b}OB\u{3}\t\u{1b}[Zé"),
            keys(&[
                "j",
                "up",
                "enter",
                "down",
                "ctrl-c",
                "tab",
                "shift-tab",
                "é"
            ])
        );
    }

    #[test]
    fn a_lone_escape_is_a_key_and_an_unknown_sequence_is_skipped() {
        assert_eq!(decode("\u{1b}"), keys(&["escape"]));
        assert_eq!(decode("\u{1b}[5~x"), keys(&["x"]));
        assert_eq!(decode("\u{1b}x"), keys(&["x"]));
    }

    #[test]
    fn only_a_plain_left_press_is_a_click() {
        assert_eq!(
            decode("\u{1b}[<0;5;3M\u{1b}[<0;5;3m\u{1b}[<64;5;3M\u{1b}[<32;5;3M\u{1b}[<4;1;1Mq"),
            vec![
                Input::Click { col: 4, row: 2 },
                Input::Click { col: 0, row: 0 },
                Input::Key("q".to_owned()),
            ]
        );
    }
}
