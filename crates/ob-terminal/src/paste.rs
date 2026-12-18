//! Paste and focus: the two non-key inputs that wrap their payload in escapes.

use crate::modes::InputModes;

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

/// The bytes for pasted text.
///
/// Control characters other than tab and line breaks are dropped (escape and the C1 set included), so a paste cannot
/// end the bracket early, inject a sequence or send a pasted `^C`. Without bracketed paste, line breaks become
/// carriage returns as a typed Enter would.
#[must_use]
pub fn encode_paste(text: &str, modes: InputModes) -> Vec<u8> {
    let layout = |ch: char| matches!(ch, '\t' | '\n' | '\r');
    let clean: String = text
        .chars()
        .filter(|ch| !ch.is_control() || layout(*ch))
        .collect();
    if modes.bracketed_paste {
        return format!("{PASTE_START}{clean}{PASTE_END}").into_bytes();
    }
    clean.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
}

/// The report of a focus change, or none when the program did not ask for them.
#[must_use]
pub fn encode_focus(focused: bool, modes: InputModes) -> Option<Vec<u8>> {
    modes.focus_reporting.then(|| {
        if focused {
            b"\x1b[I".to_vec()
        } else {
            b"\x1b[O".to_vec()
        }
    })
}
