#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod dialect;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub use dialect::{bun, config};

#[derive(Debug, Default)]
pub struct Paths(GlobSet);

impl Paths {
    #[must_use]
    pub fn new(patterns: &[&str]) -> Self {
        Self::build(patterns).unwrap_or_default()
    }

    #[must_use]
    pub fn any_case(patterns: &[&str]) -> Self {
        Self::compile(patterns, true).unwrap_or_default()
    }

    #[must_use]
    pub fn is_match(&self, path: &str) -> bool {
        self.0.is_match(path)
    }

    fn build<S: AsRef<str>>(patterns: &[S]) -> Option<Self> {
        Self::compile(patterns, false)
    }

    fn compile<S: AsRef<str>>(patterns: &[S], any_case: bool) -> Option<Self> {
        let mut set = GlobSetBuilder::new();

        for pattern in patterns {
            let glob = GlobBuilder::new(pattern.as_ref())
                .literal_separator(true)
                .backslash_escape(false)
                .empty_alternates(true)
                .case_insensitive(any_case)
                .build()
                .ok()?;
            set.add(glob);
        }

        set.build().ok().map(Self)
    }
}

#[must_use]
pub fn before_word_ext(path: &str) -> Option<&str> {
    let (stem, ext) = path.rsplit_once('.')?;
    let word = !ext.is_empty()
        && ext
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');

    word.then_some(stem)
}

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
