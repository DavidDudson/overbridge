/// Bare when non-empty and all in `[A-Za-z0-9_@%+=:,./-]`, else single-quoted.
#[must_use]
pub fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_@%+=:,./-".contains(ch));

    if safe { arg.to_owned() } else { quoted(arg) }
}

/// Always single-quoted, for a word that must never read as anything but text.
#[must_use]
pub fn quoted(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("plain", "plain")]
    #[case("a/b-c_d.e:f,g=h+i%j@k", "a/b-c_d.e:f,g=h+i%j@k")]
    #[case("--x=y/z.sh", "--x=y/z.sh")]
    #[case("a b", "'a b'")]
    #[case("it's", "'it'\\''s'")]
    #[case("", "''")]
    #[case("$HOME", "'$HOME'")]
    #[case("naïve", "'naïve'")]
    fn quotes_like_typescript(#[case] arg: &str, #[case] want: &str) {
        assert_eq!(shell_quote(arg), want);
    }
}
