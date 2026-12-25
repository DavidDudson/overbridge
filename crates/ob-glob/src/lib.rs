#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]
//! The `*`-only wildcard match, built on `globset`.

use globset::GlobBuilder;

#[must_use]
pub fn wildcard(pattern: &str, text: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == text;
    }
    let mut glob = String::new();

    for (at, literal) in pattern.split('*').enumerate() {
        if at > 0 && !glob.ends_with('*') {
            glob.push('*');
        }
        glob.push_str(&globset::escape(literal));
    }

    GlobBuilder::new(&glob)
        .backslash_escape(false)
        .build()
        .is_ok_and(|built| built.compile_matcher().is_match(text))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("feat/*", "feat/a/b", true)]
    #[case("**/x", "x", false)]
    #[case("a/**/b", "a/b", false)]
    #[case("a*a", "a", false)]
    #[case("[a]?{b}*", "[a]?{b}c", true)]
    #[case("a,b*", "a,bc", true)]
    #[case("!a*", "!ab", true)]
    #[case("a\\*", "a\\b", true)]
    fn only_the_star_is_a_wildcard(#[case] pattern: &str, #[case] text: &str, #[case] want: bool) {
        assert_eq!(wildcard(pattern, text), want);
    }
}
