const BAKED: Option<&str> = option_env!("OVERBRIDGE_VERSION");

#[must_use]
pub fn next_major() -> bool {
    let version = std::env::var("OVERBRIDGE_VERSION").ok();
    let opt_in = std::env::var("OVERBRIDGE_NEXT").ok();

    decide(version.as_deref().or(BAKED), opt_in.as_deref())
}

fn decide(version: Option<&str>, opt_in: Option<&str>) -> bool {
    opt_in == Some("1") || version.is_some_and(|text| text.contains("-nightly."))
}

#[cfg(test)]
mod tests {
    use super::decide;

    #[test]
    fn only_a_nightly_or_an_opt_in_turns_breaking_changes_on() {
        let cases = [
            (Some("v2026.12.1-nightly.20261226"), None, true),
            (Some("v2026.12.1"), Some("1"), true),
            (None, Some("1"), true),
            (Some("v2026.12.1"), None, false),
            (Some("v0.1.0-dev"), Some("0"), false),
            (None, None, false),
        ];

        for (version, opt_in, want) in cases {
            assert_eq!(decide(version, opt_in), want, "{version:?} {opt_in:?}");
        }
    }
}
