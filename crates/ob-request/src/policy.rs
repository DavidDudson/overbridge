//! What an argv may look like before a request holds it (`argvProblem` in `src/request-policy.ts`).

const ARGV_MAX_ITEMS: usize = 64;
const ARGV_TOTAL_MAX: usize = 32_768;

/// The longest argument, in UTF-16 code units as JavaScript counts them.
pub const ARGV_ITEM_MAX: usize = 4096;

/// The longest reason an agent may give.
pub const WHY_MAX: usize = 1000;

/// A string's length in UTF-16 code units, the unit `String.length` counts.
pub(crate) fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `String.prototype.trim`: white space, line terminators and the byte order mark.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
}

/// Why `argv` is not an argv at all, or `None`: a non-empty list of bounded strings with no NUL, whose program is a plain word.
#[must_use]
pub fn argv_problem(argv: &[String]) -> Option<String> {
    let Some(first) = argv.first() else {
        return Some("the request has no command".to_owned());
    };

    if argv.len() > ARGV_MAX_ITEMS {
        return Some(format!("at most {ARGV_MAX_ITEMS} arguments"));
    }

    if argv.iter().any(|arg| arg.contains('\0')) {
        return Some("an argument holds a NUL byte".to_owned());
    }

    if argv.iter().any(|arg| units(arg) > ARGV_ITEM_MAX) {
        return Some(format!(
            "an argument is longer than {ARGV_ITEM_MAX} characters"
        ));
    }

    if argv.iter().map(|arg| units(arg)).sum::<usize>() > ARGV_TOTAL_MAX {
        return Some("the command is too long".to_owned());
    }

    if js_trim(first).is_empty() || first.starts_with('-') {
        return Some("the program name is empty or starts with -".to_owned());
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[rstest]
    #[case::fine(&["git", "status"], None)]
    #[case::unicode_program(&["é"], None)]
    #[case::nul(&["git", "a\0b"], Some("an argument holds a NUL byte"))]
    #[case::blank_program(&["  "], Some("the program name is empty or starts with -"))]
    #[case::dash_program(&["-rf"], Some("the program name is empty or starts with -"))]
    fn judges(#[case] items: &[&str], #[case] want: Option<&str>) {
        assert_eq!(argv_problem(&argv(items)).as_deref(), want);
    }

    #[test]
    fn an_empty_argv_has_no_command() {
        assert_eq!(
            argv_problem(&[]),
            Some("the request has no command".to_owned())
        );
    }

    #[test]
    fn limits_count_utf16_units() {
        let long = "😀".repeat(2049);

        assert_eq!(units(&long), 4098);
        assert_eq!(
            argv_problem(&[long]),
            Some("an argument is longer than 4096 characters".to_owned())
        );
        assert_eq!(
            argv_problem(&vec!["a".to_owned(); 65]),
            Some("at most 64 arguments".to_owned())
        );
    }
}
