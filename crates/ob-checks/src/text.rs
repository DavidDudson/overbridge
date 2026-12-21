//! Text pieces the two views share.

use ob_termtext::{cell, fit, strip_control, text_width};

/// Tokens as `850`, `3.4k`, `12k`, `1.2M` (`tokenText` of `src/context-stats.ts`).
#[must_use]
pub fn token_text(count: i64) -> String {
    let abs = count.unsigned_abs();
    let sign = if count < 0 { "-" } else { "" };

    if abs < 1000 {
        count.to_string()
    } else if abs < 10_000 {
        format!("{sign}{}k", to_fixed_1(abs, 1000))
    } else if abs < 1_000_000 {
        // Math.round: a half goes up, so -10.5 is -10
        format!("{}k", count.saturating_add(500).div_euclid(1000))
    } else {
        format!("{sign}{}M", to_fixed_1(abs, 1_000_000))
    }
}

/// `(abs / div).toFixed(1)`: a tie the double holds exactly (1.25) rounds up, where Rust's formatting rounds to even.
fn to_fixed_1(abs: u64, div: u64) -> String {
    if abs.checked_rem(div.saturating_div(2)) == Some(div.saturating_div(4)) {
        let tenths = abs
            .saturating_mul(10)
            .checked_div(div)
            .unwrap_or(0)
            .saturating_add(1);

        return format!(
            "{}.{}",
            tenths.saturating_div(10),
            tenths.checked_rem(10).unwrap_or(0)
        );
    }

    let shown = |number: u64| f64::from(u32::try_from(number).unwrap_or(u32::MAX));

    format!("{:.1}", shown(abs) / shown(div))
}

/// An icon fitted to two columns.
pub(crate) fn icon_cell(icon: Option<&str>, columns: usize) -> String {
    let clean = strip_control(icon.unwrap_or(""));

    if text_width(&clean) <= columns {
        cell(&clean, columns)
    } else {
        fit(&clean, columns)
    }
}

/// `text` cut to `columns` characters, then padded to them.
pub(crate) fn column(text: &str, columns: usize) -> String {
    cell(&text.chars().take(columns).collect::<String>(), columns)
}
