//! The JavaScript string and number behaviour the TypeScript command relied on: what `trim` and `\s` count as white space, UTF-16
//! lengths and cuts, and how `JSON.stringify` prints a value.

use serde_json::Value;

/// JavaScript's white space: Unicode white space and the byte order mark, but not U+0085.
pub(crate) const fn is_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

/// `text.trim()`.
pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `text.length`: the UTF-16 units.
pub(crate) fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.slice(0, units)`, cut before a character that would not fit whole.
pub(crate) fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut used = 0_usize;

    for (at, ch) in text.char_indices() {
        let next = used.saturating_add(ch.len_utf16());

        if next > units {
            return text.get(..at).unwrap_or_default();
        }
        used = next;
    }

    text
}

/// `text.replace(/\s+/g, " ").trim()`.
pub(crate) fn one_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for ch in text.chars() {
        if is_space(ch) {
            gap = true;
        } else {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(ch);
        }
    }

    out
}

/// `text.replace(/<!--[\s\S]*?-->/g, with)`: each comment, up to the first `-->` after it, replaced.
pub(crate) fn strip_comments(text: &str, with: &str) -> String {
    let mut out = String::new();
    let mut rest = text;

    while let Some((before, after_open)) = rest.split_once("<!--") {
        let Some((_, after_close)) = after_open.split_once("-->") else {
            break;
        };

        out.push_str(before);
        out.push_str(with);
        rest = after_close;
    }
    out.push_str(rest);

    out
}

/// Whether a number is an integer (`Number.isInteger`).
pub(crate) const fn is_whole(number: f64) -> bool {
    number.is_finite() && number.fract().abs().to_bits() == 0
}

/// A whole number above 0 that a line or a PR number can be, as JavaScript's `Number.isInteger(n) && n > 0` reads it.
pub(crate) fn positive(number: f64) -> Option<u64> {
    if is_whole(number) && number > 0.0 && number < 9_007_199_254_740_992.0 {
        format!("{number:.0}").parse().ok()
    } else {
        None
    }
}

/// A number as `String(number)` prints it.
pub(crate) fn number_text(number: f64) -> String {
    if number.abs().to_bits() == 0 {
        "0".to_owned()
    } else if is_whole(number) && number.abs() < 1e21 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// `JSON.stringify(value)`; a missing value (`undefined`) prints as `undefined`.
pub(crate) fn stringify(value: Option<&Value>) -> String {
    value.map_or_else(|| "undefined".to_owned(), text_of)
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number
            .as_f64()
            .map_or_else(|| "null".to_owned(), number_text),
        Value::String(text) => serde_json::to_string(text).unwrap_or_default(),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(text_of).collect::<Vec<_>>().join(",")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!(
                    "{}:{}",
                    serde_json::to_string(key).unwrap_or_default(),
                    text_of(item)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn white_space_is_javascripts() {
        let table = [
            ("  a \u{a0}\n b\u{feff}", "a b"),
            ("\u{85}x", "\u{85}x"),
            ("a\t\t\tb", "a b"),
            ("   ", ""),
        ];

        for (given, want) in table {
            assert_eq!(one_line(given), want, "{given:?}");
        }
        assert_eq!(trim("\u{2028} x \u{3000}"), "x");
    }

    #[test]
    fn a_comment_ends_at_the_first_close() {
        assert_eq!(
            strip_comments("a<!-- x -->b<!-- y --> --> c<!-- open", "_"),
            "a_b_ --> c<!-- open"
        );
        assert_eq!(strip_comments("<!-->x", "_"), "<!-->x");
    }

    #[test]
    fn a_cut_counts_utf16_units() {
        assert_eq!(utf16_len("a\u{1f600}"), 3);
        assert_eq!(utf16_prefix("a\u{1f600}b", 2), "a");
        assert_eq!(utf16_prefix("a\u{1f600}b", 3), "a\u{1f600}");
        assert_eq!(utf16_prefix("abc", 9), "abc");
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        let table = [
            (0.0, "0"),
            (-0.0, "0"),
            (12.0, "12"),
            (-3.0, "-3"),
            (1.5, "1.5"),
            (100.0, "100"),
        ];

        for (given, want) in table {
            assert_eq!(number_text(given), want, "{given}");
        }
        assert_eq!(positive(7.0), Some(7));
        assert_eq!(positive(0.0), None);
        assert_eq!(positive(-2.0), None);
        assert_eq!(positive(1.5), None);
    }

    #[test]
    fn stringify_is_json_stringify() {
        let value = json!({"a": [1.0, "x\n", null, true], "b": {"c": 2.5}});

        assert_eq!(
            stringify(Some(&value)),
            r#"{"a":[1,"x\n",null,true],"b":{"c":2.5}}"#
        );
        assert_eq!(stringify(None), "undefined");
    }
}
