//! JavaScript string and number semantics.

use ob_units::Count;
use serde_json::{Map, Number, Value};

/// JavaScript's `\s`, which `trim` also strips.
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

pub(crate) fn len16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)` in UTF-16 units; a split surrogate pair is dropped whole.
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

/// `s.slice(-n)`, same split-pair rule.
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

/// Printed as JavaScript would: whole numbers without a fraction.
pub(crate) fn num(name: f64) -> Value {
    // A double prints its whole part in full, so a whole number reads back as an integer.
    if let Ok(whole) = format!("{name}").parse::<i64>()
        && !(whole == 0 && name.is_sign_negative())
    {
        Value::from(whole)
    } else {
        Number::from_f64(name).map_or(Value::Null, Value::Number)
    }
}

/// Before the epoch is 0.
pub(crate) fn ms_float(millis: i64) -> f64 {
    Count::from(u64::try_from(millis).unwrap_or(0)).to_float()
}

pub(crate) fn len_float(len: usize) -> f64 {
    Count::from(u64::try_from(len).unwrap_or(u64::MAX)).to_float()
}

/// Finite numbers only.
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

/// Atomic: temp file beside the target, then rename.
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
