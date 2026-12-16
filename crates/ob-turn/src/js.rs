//! The corners of JavaScript string and number handling the ported code leans on.

use serde_json::{Map, Number, Value};

/// A character `\s` matches in JavaScript (and `String.prototype.trim` strips).
pub(crate) const fn is_js_space(c: char) -> bool {
    matches!(
        c,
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

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.replace(/\s+/g, " ").trim()`.
pub(crate) fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;

    for c in s.chars() {
        if is_js_space(c) {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(c);
        }
    }

    if gap {
        out.push(' ');
    }

    js_trim(&out).to_owned()
}

/// `s.length`: UTF-16 code units.
pub(crate) fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)`. A surrogate pair the cut would split is dropped whole (a Rust string cannot hold half of one).
pub(crate) fn head16(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();

    for c in s.chars() {
        used += c.len_utf16();

        if used > n {
            break;
        }
        out.push(c);
    }

    out
}

/// `s.slice(-n)`, with the same rule for a split pair.
pub(crate) fn tail16(s: &str, n: usize) -> String {
    let total = len16(s);

    if total <= n {
        return s.to_owned();
    }

    let mut skip = total - n;
    let mut out = String::new();

    for c in s.chars() {
        if skip > 0 {
            skip = skip.saturating_sub(c.len_utf16());
        } else {
            out.push(c);
        }
    }

    out
}

/// A JSON number the way JavaScript would print the value: whole numbers without a fraction.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a whole number below 2^53 survives the round trip, checked by bits"
)]
pub(crate) fn num(n: f64) -> Value {
    let whole = n as i64;

    if (whole as f64).to_bits() == n.to_bits() {
        Value::from(whole)
    } else {
        Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// `numberField`: a finite number.
pub(crate) fn num_field(o: &Map<String, Value>, key: &str) -> Option<f64> {
    o.get(key).and_then(Value::as_f64)
}

pub(crate) fn str_field<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

pub(crate) fn obj_field<'a>(
    o: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a Map<String, Value>> {
    o.get(key).and_then(Value::as_object)
}

/// Atomic write: a temp file beside the target, then a rename.
pub(crate) fn write_atomic(
    file: &std::path::Path,
    bytes: &[u8],
    mode: Option<u32>,
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);

    if let Some(mode) = mode {
        options.mode(mode);
    }

    let written = options
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| std::fs::rename(&tmp, file));

    if written.is_err() {
        std::fs::remove_file(&tmp).unwrap_or_default();
    }

    written
}
