//! Splits a command into simple commands with quotes removed; refuses what a word list cannot show safely.

use thiserror::Error;

use crate::ast;

/// The `error` text is the phrase the orchestrator's refusal names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refused {
    #[error("command substitution")]
    CommandSubstitution,
    #[error("process substitution")]
    ProcessSubstitution,
    #[error("redirection")]
    Redirection,
    /// Not to a descriptor or /dev/null.
    #[error("redirection to a file")]
    FileRedirection,
    #[error("syntax that does not parse")]
    Unparsed,
}

/// Splits on `;`, `&&`, `||`, `|`, `&` and newlines, nested commands included.
///
/// # Errors
/// [`Refused`]: substitution, a line that does not parse, a heredoc, or redirection that could write a file.
pub fn split_command(cmd: &str) -> Result<Vec<Vec<String>>, Refused> {
    let script = ast::parse(cmd);

    let refused = script
        .refused
        .or_else(|| script.unparsed.then_some(Refused::Unparsed));

    refused.map_or(Ok(script.commands), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn words(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| row.iter().map(|word| (*word).to_owned()).collect())
            .collect()
    }

    #[rstest]
    #[case::chain("a b && c; d | e", &[&["a", "b"][..], &["c"][..], &["d"][..], &["e"][..]])]
    #[case::quotes("git commit -m 'a b' \"c d\"", &[&["git", "commit", "-m", "a b", "c d"][..]])]
    #[case::empty_quoted_word("x '' y", &[&["x", "", "y"][..]])]
    #[case::escape("a\\ b c", &[&["a b", "c"][..]])]
    #[case::descriptor("make 2>&1 | tail", &[&["make"][..], &["tail"][..]])]
    #[case::dev_null("make >/dev/null", &[&["make"][..]])]
    #[case::input_redirect("cat < in", &[&["cat", "in"][..]])]
    #[case::background("a & b", &[&["a"][..], &["b"][..]])]
    fn splits(#[case] cmd: &str, #[case] want: &[&[&str]]) {
        assert_eq!(split_command(cmd), Ok(words(want)));
    }

    #[rstest]
    #[case::backtick("echo `x`", Refused::CommandSubstitution)]
    #[case::dollar("echo $(x)", Refused::CommandSubstitution)]
    #[case::process("diff <(a) b", Refused::ProcessSubstitution)]
    #[case::read_write("a <> b", Refused::Redirection)]
    #[case::file("echo x > out", Refused::FileRedirection)]
    #[case::append("echo x >> out", Refused::FileRedirection)]
    #[case::open_quote("echo 'x", Refused::Unparsed)]
    #[case::heredoc("cat <<E\nx\nE", Refused::Redirection)]
    fn refuses(#[case] cmd: &str, #[case] want: Refused) {
        assert_eq!(split_command(cmd), Err(want));
    }
}
