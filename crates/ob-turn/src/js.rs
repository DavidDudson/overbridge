//! The corners of JavaScript string and number handling the ported code leans on.

use ob_units::Count;
use serde_json::{Map, Number, Value};

/// A character `\s` matches in JavaScript (and `String.prototype.trim` strips).
pub(crate) const fn is_js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `s.replace(/\s+/g, " ").trim()`.
pub(crate) fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;

    for ch in text.chars() {
        if is_js_space(ch) {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(ch);
        }
    }

    if gap {
        out.push(' ');
    }

    js_trim(&out).to_owned()
}

/// `s.length`: UTF-16 code units.
pub(crate) fn len16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)`. A surrogate pair the cut would split is dropped whole (a Rust string cannot hold half of one).
pub(crate) fn head16(text: &str, name: usize) -> String {
    let mut used = 0_usize;
    let mut out = String::new();

    for ch in text.chars() {
        used = used.saturating_add(ch.len_utf16());

        if used > name {
            break;
        }
        out.push(ch);
    }

    out
}

/// `s.slice(-n)`, with the same rule for a split pair.
pub(crate) fn tail16(text: &str, name: usize) -> String {
    let total = len16(text);

    if total <= name {
        return text.to_owned();
    }

    let mut skip = total.saturating_sub(name);
    let mut out = String::new();

    for ch in text.chars() {
        if skip > 0 {
            skip = skip.saturating_sub(ch.len_utf16());
        } else {
            out.push(ch);
        }
    }

    out
}

/// A JSON number the way JavaScript would print the value: whole numbers without a fraction.
pub(crate) fn num(name: f64) -> Value {
    // a double prints its whole part in full, so a whole number reads back as the integer it is
    if let Ok(whole) = format!("{name}").parse::<i64>()
        && !(whole == 0 && name.is_sign_negative())
    {
        Value::from(whole)
    } else {
        Number::from_f64(name).map_or(Value::Null, Value::Number)
    }
}

/// Epoch milliseconds as a double, as JavaScript holds them; a time before the epoch is 0.
pub(crate) fn ms_float(millis: i64) -> f64 {
    Count::from(u64::try_from(millis).unwrap_or(0)).to_float()
}

/// A length as a double.
pub(crate) fn len_float(len: usize) -> f64 {
    Count::from(u64::try_from(len).unwrap_or(u64::MAX)).to_float()
}

/// `numberField`: a finite number.
pub(crate) fn num_field(opts: &Map<String, Value>, key: &str) -> Option<f64> {
    opts.get(key).and_then(Value::as_f64)
}

pub(crate) fn str_field<'a>(opts: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    opts.get(key).and_then(Value::as_str)
}

pub(crate) fn obj_field<'a>(
    opts: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a Map<String, Value>> {
    opts.get(key).and_then(Value::as_object)
}

/// Atomic write: a temp file beside the target, then a rename.
pub(crate) fn write_atomic(
    file: &std::path::Path,
    bytes: &[u8],
    mode: Option<u32>,
) -> std::io::Result<()> {
    mode.map_or_else(
        || ob_fs::write_atomic(file, bytes),
        |mode| ob_fs::write_atomic_mode(file, bytes, mode),
    )
    .map_err(Into::into)
}
