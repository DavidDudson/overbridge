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
    #[error("shell syntax beyond plain commands")]
    Complex,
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
        .or_else(|| script.unparsed.then_some(Refused::Unparsed))
        .or_else(|| script.complex.then_some(Refused::Complex));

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
    #[case::escaped_blank_comment("ls \\ #; rm x", Refused::Unparsed)]
    #[case::vertical_tab_comment("ls \u{b}#; rm x", Refused::Unparsed)]
    #[case::form_feed_comment("ls \u{c}#; rm x", Refused::Unparsed)]
    #[case::return_comment("ls \r#; rm x", Refused::Unparsed)]
    #[case::newline_escaped_name("ls\n\\rm x", Refused::Unparsed)]
    #[case::newline_after_equals("ls ==\nrm x", Refused::Unparsed)]
    #[case::newline_after_match("ls =~\nrm x", Refused::Unparsed)]
    #[case::newline_after_herestring_dollar("ls <<<$\nrm x", Refused::Unparsed)]
    #[case::newline_after_assigned_dollar("X=$\nrm x", Refused::Unparsed)]
    #[case::continued_word("tr\\\nuncate f", Refused::Unparsed)]
    #[case::continued_escaped_operator("A=\\;\\\nls rm x", Refused::Unparsed)]
    #[case::spaced_dollar("X=$ rm x", Refused::Unparsed)]
    #[case::equals_token("ls ==;rm x", Refused::Unparsed)]
    #[case::named_descriptor("X=1 {v}>/dev/null rm x", Refused::Unparsed)]
    #[case::backtick_in_expansion("echo ${x:-`rm y`}", Refused::Unparsed)]
    #[case::process_in_expansion("echo ${x:-<(rm y)}", Refused::Unparsed)]
    #[case::arithmetic("echo $((x))", Refused::Complex)]
    #[case::old_arithmetic("echo $[x]", Refused::Complex)]
    #[case::arithmetic_command("((x))", Refused::Complex)]
    #[case::test_command("[[ -v x ]]", Refused::Complex)]
    #[case::subscript("echo ${a['x']}", Refused::Complex)]
    #[case::subshell("(ls)", Refused::Complex)]
    #[case::brace_group("{ ls; }", Refused::Complex)]
    #[case::conditional("if ls; then ls; fi", Refused::Complex)]
    #[case::function("f() { ls; }", Refused::Complex)]
    #[case::leading_input("<ls rm x", Refused::Complex)]
    #[case::input_before_args("git <status push", Refused::Complex)]
    #[case::herestring("git <<<status push", Refused::Complex)]
    fn refuses(#[case] cmd: &str, #[case] want: Refused) {
        assert_eq!(split_command(cmd), Err(want));
    }

    #[rstest]
    #[case::after_and("cd x &&\\\n  ls", &[&["cd", "x"][..], &["ls"][..]])]
    #[case::after_pipe("ls |\\\nwc", &[&["ls"][..], &["wc"][..]])]
    fn splits_a_line_continued_after_an_operator(#[case] cmd: &str, #[case] want: &[&[&str]]) {
        let want = want
            .iter()
            .map(|words| words.iter().map(|word| (*word).to_owned()).collect())
            .collect();

        assert_eq!(split_command(cmd), Ok(want));
    }
}
