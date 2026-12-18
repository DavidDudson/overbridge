//! Paste and focus: the two non-key inputs that wrap their payload in escapes.

use crate::modes::InputModes;

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

/// The bytes for pasted text.
///
/// Escape characters are dropped, so a paste cannot end the bracket early or inject a sequence. Without bracketed
/// paste, line breaks become carriage returns as a typed Enter would.
#[must_use]
pub fn encode_paste(text: &str, modes: InputModes) -> Vec<u8> {
    let clean: String = text.chars().filter(|ch| *ch != '\x1b').collect();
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
