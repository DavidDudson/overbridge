//! What JavaScript prints and compares, for the commands that must match the TypeScript output byte for byte.

use std::cmp::Ordering;

/// `String(number)`: the shortest digits that read back the same, in JavaScript's fixed or exponent layout.
pub(crate) fn number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }

    let sign = if value < 0.0 { "-" } else { "" };
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let point: i32 = exponent.parse::<i32>().unwrap_or(0).saturating_add(1);
    let count = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let body = if count <= point && point <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(point.saturating_sub(count)).unwrap_or(0))
        )
    } else if 0 < point && point <= 21 {
        let (whole, fraction) = digits.split_at(usize::try_from(point).unwrap_or(0));

        format!("{whole}.{fraction}")
    } else if -6 < point && point <= 0 {
        format!(
            "0.{}{digits}",
            "0".repeat(usize::try_from(point.saturating_neg()).unwrap_or(0))
        )
    } else {
        let power = point.saturating_sub(1);
        let sign_of_power = if power < 0 { "-" } else { "+" };
        let (first, rest) = digits.split_at(1);
        let lead = if rest.is_empty() {
            first.to_owned()
        } else {
            format!("{first}.{rest}")
        };

        format!("{lead}e{sign_of_power}{}", power.abs())
    };

    format!("{sign}{body}")
}

/// JavaScript's `<` on strings: by UTF-16 code unit, which differs from byte order above U+FFFF.
pub(crate) fn cmp_utf16(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(2.0, "2")]
    #[case(1.5, "1.5")]
    #[case(0.25, "0.25")]
    #[case(1e-7, "1e-7")]
    #[case(0.000_001, "0.000001")]
    #[case(1.5e-7, "1.5e-7")]
    #[case(1e21, "1e+21")]
    #[case(1e20, "100000000000000000000")]
    #[case(-3.5, "-3.5")]
    #[case(-0.0, "0")]
    #[case(123_456.789, "123456.789")]
    #[case(5e-324, "5e-324")]
    #[case(1.797_693_134_862_315_7e308, "1.7976931348623157e+308")]
    fn numbers_print_as_javascript_does(#[case] value: f64, #[case] want: &str) {
        assert_eq!(number(value), want);
    }

    #[test]
    fn an_astral_character_sorts_before_a_high_bmp_one() {
        assert_eq!(cmp_utf16("😀", "～"), Ordering::Less);
        assert_eq!("😀".cmp("～"), Ordering::Greater);
    }
}
