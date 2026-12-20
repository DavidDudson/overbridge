//! Number words of `src/history-report.ts` and `src/context-stats.ts`, printed the way JavaScript prints them.

use ob_history::num::{js_str, round_js, to_f64, to_fixed};

/// `1h05m`, `4m12s`, `3.4s`, `120ms`: the shortest honest form of a duration.
pub(crate) fn duration(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", js_str(round_js(ms)));
    }

    if ms < 10_000.0 {
        return format!("{}s", to_fixed(ms / 1000.0, 1));
    }

    let seconds = round_js(ms / 1000.0);

    if seconds < 60.0 {
        return format!("{}s", js_str(seconds));
    }

    let minutes = (seconds / 60.0).floor();

    if minutes < 60.0 {
        return format!("{}m{:0>2}s", js_str(minutes), js_str(seconds % 60.0));
    }

    format!(
        "{}h{:0>2}m",
        js_str((minutes / 60.0).floor()),
        js_str(minutes % 60.0)
    )
}

/// `duration` of a whole number of milliseconds.
pub(crate) fn duration_ms(ms: i64) -> String {
    duration(to_f64(ms))
}

/// `512K`, `1.9G`, `639M`: a size in kibibytes.
pub(crate) fn format_kb(kb: f64) -> String {
    if kb >= 1_048_576.0 {
        format!("{}G", to_fixed(kb / 1024.0 / 1024.0, 1))
    } else if kb >= 1024.0 {
        format!("{}M", js_str(round_js(kb / 1024.0)))
    } else {
        format!("{}K", js_str(round_js(kb)))
    }
}

/// `12%` or `0.4%` for a CPU share.
pub(crate) fn format_cpu(percent: f64) -> String {
    if percent >= 10.0 {
        format!("{}%", js_str(round_js(percent)))
    } else {
        format!("{}%", to_fixed(percent, 1))
    }
}

/// `12%`: a whole percent.
pub(crate) fn whole_percent(percent: f64) -> String {
    format!("{}%", js_str(round_js(percent)))
}

/// `12.4%`: `part` of `whole` with one decimal.
pub(crate) fn pct(part: f64, whole: f64) -> String {
    let share = if whole > 0.0 {
        round_js(part / whole * 1000.0) / 10.0
    } else {
        0.0
    };

    format!("{}%", to_fixed(share, 1))
}

/// Tokens as `850`, `3.4k`, `12k`, `1.2M`; `-` when unknown.
pub(crate) fn token_text(size: Option<i64>) -> String {
    let Some(size) = size else {
        return "-".to_owned();
    };
    let value = to_f64(size);
    let abs = value.abs();

    if abs < 1000.0 {
        size.to_string()
    } else if abs < 10_000.0 {
        signed(value, &to_fixed(abs / 1000.0, 1), "k")
    } else if abs < 1_000_000.0 {
        format!("{}k", js_str(round_js(value / 1000.0)))
    } else {
        signed(value, &to_fixed(abs / 1_000_000.0, 1), "M")
    }
}

/// `body`, the size of a value without its sign, with the sign put back in front.
fn signed(value: f64, body: &str, unit: &str) -> String {
    format!("{}{body}{unit}", if value < 0.0 { "-" } else { "" })
}

/// `1.2M`, `34.5k`, `812`: a token count.
pub(crate) fn format_tokens(count: f64) -> String {
    if count >= 1e6 {
        format!("{}M", to_fixed(count / 1e6, 1))
    } else if count >= 1e4 {
        format!("{}k", to_fixed(count / 1e3, 1))
    } else {
        js_str(round_js(count))
    }
}

/// `$1.23`, `<$0.01`: a cost for display.
pub(crate) fn format_usd(usd: f64) -> String {
    if usd > 0.0 && usd < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${}", to_fixed(usd, 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn duration_matches_the_typescript() {
        let cases = [
            (0, "0ms"),
            (999, "999ms"),
            (1000, "1.0s"),
            (1150, "1.1s"),
            (1250, "1.3s"),
            (9999, "10.0s"),
            (10_000, "10s"),
            (59_499, "59s"),
            (59_500, "1m00s"),
            (252_000, "4m12s"),
            (3_900_000, "1h05m"),
        ];

        for (ms, want) in cases {
            assert_eq!(duration_ms(ms), want, "{ms}");
        }
    }

    #[test]
    fn token_text_matches_the_typescript() {
        let cases = [
            (None, "-"),
            (Some(850), "850"),
            (Some(3400), "3.4k"),
            (Some(12_000), "12k"),
            (Some(1_200_000), "1.2M"),
            (Some(-1500), "-1.5k"),
        ];

        for (size, want) in cases {
            assert_eq!(token_text(size), want, "{size:?}");
        }
    }
}
