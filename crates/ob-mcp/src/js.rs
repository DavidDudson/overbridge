//! The JavaScript string and number rules the replies depend on, so they match the TypeScript server's byte for byte.

/// ECMAScript `\s`, and what `String.prototype.trim` removes. Rust's `char::is_whitespace` differs (it has U+0085, lacks U+FEFF).
pub const fn is_space(c: char) -> bool {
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

/// `s.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.trimStart()`.
pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `s.length`: UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, units)`, cut back to a character boundary: a cut through a surrogate pair drops the whole character.
pub fn utf16_prefix(s: &str, units: usize) -> &str {
    let mut used = 0;

    for (at, c) in s.char_indices() {
        used += c.len_utf16();

        if used > units {
            return s.get(..at).unwrap_or_default();
        }
    }

    s
}

/// `String(x)` for a number: the shortest digits that read back, in JavaScript's fixed and exponent layouts.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return String::from("NaN");
    }

    if x == 0.0 {
        return String::from("0");
    }

    if x.is_infinite() {
        return String::from(if x > 0.0 { "Infinity" } else { "-Infinity" });
    }

    let sign = if x < 0.0 { "-" } else { "" };
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let k = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let n = exp + 1;
    let zeros = |count: i32| "0".repeat(usize::try_from(count).unwrap_or(0));

    let body = if k <= n && n <= 21 {
        format!("{digits}{}", zeros(n - k))
    } else if 0 < n && n <= 21 {
        let (whole, fraction) = digits
            .split_at_checked(usize::try_from(n).unwrap_or(0))
            .unwrap_or((&digits, ""));
        format!("{whole}.{fraction}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", zeros(-n))
    } else {
        let e = n - 1;
        let e_sign = if e < 0 { '-' } else { '+' };
        let (first, rest) = digits.split_at_checked(1).unwrap_or((&digits, ""));
        let point = if rest.is_empty() { "" } else { "." };
        format!("{first}{point}{rest}e{e_sign}{}", e.abs())
    };

    format!("{sign}{body}")
}

fn parse_radix(digits: &str, radix: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }

    let mut value = 0.0_f64;

    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => value = value.mul_add(f64::from(radix), f64::from(d)),
            None => return f64::NAN,
        }
    }

    value
}

/// `Number(s)` for a string: NaN when it is no number.
pub fn parse_number(s: &str) -> f64 {
    let t = trim(s);

    if t.is_empty() {
        return 0.0;
    }

    for (letter, radix) in [('x', 16), ('b', 2), ('o', 8)] {
        let prefixed = t
            .strip_prefix('0')
            .and_then(|r| r.strip_prefix([letter, letter.to_ascii_uppercase()]));

        if let Some(digits) = prefixed {
            return parse_radix(digits, radix);
        }
    }

    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }

    // Rust also reads "inf" and "nan"; JavaScript does not
    if !t.chars().all(|c| c.is_ascii_digit() || ".eE+-".contains(c)) {
        return f64::NAN;
    }

    t.parse().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(0.0, "0")]
    #[case(-0.0, "0")]
    #[case(1.0, "1")]
    #[case(-5.0, "-5")]
    #[case(2.5, "2.5")]
    #[case(0.1, "0.1")]
    #[case(100.0, "100")]
    #[case(123_456.789, "123456.789")]
    #[case(1e21, "1e+21")]
    #[case(1e20, "100000000000000000000")]
    #[case(1.5e300, "1.5e+300")]
    #[case(1e-6, "0.000001")]
    #[case(1e-7, "1e-7")]
    #[case(1.234e-7, "1.234e-7")]
    #[case(f64::INFINITY, "Infinity")]
    fn number_text(#[case] x: f64, #[case] want: &str) {
        assert_eq!(number_to_string(x), want);
    }

    #[rstest]
    #[case("24", 24.0)]
    #[case("  0.5 ", 0.5)]
    #[case(".5", 0.5)]
    #[case("1e2", 100.0)]
    #[case("0x10", 16.0)]
    #[case("0b11", 3.0)]
    #[case("-3", -3.0)]
    #[case("", 0.0)]
    fn numbers(#[case] s: &str, #[case] want: f64) {
        assert!((parse_number(s) - want).abs() < f64::EPSILON, "{s}");
    }

    #[rstest]
    #[case("abc")]
    #[case("inf")]
    #[case("nan")]
    #[case("1e")]
    #[case("0x")]
    #[case("1_0")]
    #[case("24h")]
    fn not_numbers(#[case] s: &str) {
        assert!(parse_number(s).is_nan(), "{s}");
    }

    #[test]
    fn infinity_is_a_number_but_not_finite() {
        assert!(parse_number("Infinity").is_infinite());
        assert!(parse_number("-Infinity").is_infinite());
    }

    #[test]
    fn trim_follows_ecmascript() {
        assert_eq!(trim("\u{feff} a\u{a0}"), "a");
        assert_eq!(trim("\u{85}a"), "\u{85}a");
    }

    #[test]
    fn utf16_prefix_never_splits_a_pair() {
        assert_eq!(utf16_len("a\u{1f600}"), 3);
        assert_eq!(utf16_prefix("a\u{1f600}b", 2), "a");
        assert_eq!(utf16_prefix("a\u{1f600}b", 3), "a\u{1f600}");
        assert_eq!(utf16_prefix("ab", 9), "ab");
    }
}
