use crate::modes::InputModes;

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

/// Drops control characters other than tab and line breaks (escape and the C1 set included).
///
/// So a paste cannot end the bracket early, inject a sequence or send `^C`. Without bracketed paste, line breaks
/// become carriage returns, as a typed Enter would.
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

/// None when the program did not ask for focus reports.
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
