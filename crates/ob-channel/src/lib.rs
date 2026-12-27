//! Whether this build takes breaking changes: a nightly, or `OVERBRIDGE_NEXT=1`.

#[must_use]
pub fn next_major() -> bool {
    let opt_in = std::env::var("OVERBRIDGE_NEXT").ok();

    decide(env!("CARGO_PKG_VERSION"), opt_in.as_deref())
}

fn decide(version: &str, opt_in: Option<&str>) -> bool {
    opt_in == Some("1") || version.contains("-nightly.")
}

#[cfg(test)]
mod tests {
    use super::decide;

    #[test]
    fn only_a_nightly_or_an_opt_in_turns_breaking_changes_on() {
        let cases = [
            ("2026.12.1-nightly.20261226", None, true),
            ("2026.12.1", Some("1"), true),
            ("2026.12.1", None, false),
            ("0.1.0-dev", Some("0"), false),
        ];

        for (version, opt_in, want) in cases {
            assert_eq!(decide(version, opt_in), want, "{version:?} {opt_in:?}");
        }
    }
}
