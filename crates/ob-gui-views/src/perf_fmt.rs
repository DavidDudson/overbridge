fn tenths(value: f64) -> String {
    format!("{:.1}", (value * 10.0).round() / 10.0)
}

pub(crate) fn number(value: f64) -> String {
    format!("{}", value.round())
}

pub(crate) fn duration(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", number(ms));
    }
    if ms < 10_000.0 {
        return format!("{}s", tenths(ms / 1000.0));
    }
    let seconds = (ms / 1000.0).round();
    if seconds < 60.0 {
        return format!("{seconds}s");
    }
    let minutes = (seconds / 60.0).floor();
    if minutes < 60.0 {
        return format!("{minutes}m{:0>2}s", number(seconds % 60.0));
    }

    format!(
        "{}h{:0>2}m",
        (minutes / 60.0).floor(),
        number(minutes % 60.0)
    )
}

/// A token count split from a total, `unknown` when the record could not be split.
pub(crate) fn split_tokens(count: Option<f64>) -> String {
    count.map_or_else(|| "unknown".to_owned(), tokens)
}

pub(crate) fn tokens(count: f64) -> String {
    if count >= 1e6 {
        format!("{}M", tenths(count / 1e6))
    } else if count >= 1e4 {
        format!("{}k", tenths(count / 1e3))
    } else {
        number(count)
    }
}

pub(crate) fn usd(value: f64) -> String {
    if value > 0.0 && value < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${value:.2}")
    }
}

pub(crate) fn percent(part: f64, whole: f64) -> String {
    let share = if whole > 0.0 {
        part / whole * 100.0
    } else {
        0.0
    };

    format!("{}%", tenths(share))
}

pub(crate) fn counted(count: f64, word: &str) -> String {
    let plural = if count.total_cmp(&1.0).is_eq() {
        ""
    } else {
        "s"
    };

    format!("{} {word}{plural}", number(count))
}

pub(crate) fn ago(ms: f64) -> String {
    let minutes = (ms.max(0.0) / 60_000.0).floor();

    if minutes < 60.0 {
        format!("{minutes}m")
    } else if minutes < 1440.0 {
        format!("{}h", (minutes / 60.0).floor())
    } else {
        format!("{}d", (minutes / 1440.0).floor())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(999.0, "999ms")]
    #[case(1250.0, "1.3s")]
    #[case(59_499.0, "59s")]
    #[case(59_500.0, "1m00s")]
    #[case(3_900_000.0, "1h05m")]
    fn a_duration_reads_as_the_pane_prints_it(#[case] ms: f64, #[case] want: &str) {
        assert_eq!(duration(ms), want);
    }

    #[test]
    fn tokens_and_money_shorten_as_the_pane_does() {
        let got = [
            tokens(9999.0),
            tokens(38_400.0),
            tokens(1_200_000.0),
            usd(0.004),
            usd(3.0),
            percent(10.0, 80.0),
            ago(7_200_000.0),
        ];

        assert_eq!(
            got,
            ["9999", "38.4k", "1.2M", "<$0.01", "$3.00", "12.5%", "2h"]
        );
    }
}
