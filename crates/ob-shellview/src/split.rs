//! A shell command as a list of simple commands, each a list of words with quotes removed. Port of `splitCommand` in
//! `src/guard-orchestrator.ts`: it refuses what a word list cannot show safely.

use std::sync::LazyLock;

use regress::Regex;
use thiserror::Error;

use crate::js::{is_ws, re};

/// Redirections that cannot write a file: to another descriptor or to /dev/null.
static SAFE_REDIRECT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^>>?\s*(?:&\d|/dev/null(?![^\s;&|]))", ""));

/// What a word list cannot show safely. The text is the phrase the orchestrator's refusal names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refused {
    /// A backtick or `$(`.
    #[error("command substitution")]
    CommandSubstitution,
    /// `<(` or `>(`.
    #[error("process substitution")]
    ProcessSubstitution,
    /// `<>`.
    #[error("redirection")]
    Redirection,
    /// A `>` that is not to another descriptor or /dev/null.
    #[error("redirection to a file")]
    FileRedirection,
    /// A quote that never closes.
    #[error("an unterminated quote")]
    UnterminatedQuote,
}

#[derive(Default)]
struct Parts {
    segments: Vec<Vec<String>>,
    words: Vec<String>,
    word: String,
    in_word: bool,
}

impl Parts {
    fn end_word(&mut self) {
        if self.in_word {
            self.words.push(std::mem::take(&mut self.word));
        }

        self.word.clear();
        self.in_word = false;
    }

    fn end_segment(&mut self) {
        self.end_word();

        if !self.words.is_empty() {
            self.segments.push(std::mem::take(&mut self.words));
        }
    }
}

/// Scanner state for [`split_command`].
struct Splitter {
    chars: Vec<char>,
    index: usize,
    parts: Parts,
    quote: Option<char>,
}

impl Splitter {
    /// Skip to the next character and add it to the word as is.
    fn push_escaped(&mut self) {
        self.index = self.index.saturating_add(1);
        self.parts.word.extend(self.chars.get(self.index));
    }

    fn double_quoted(&mut self, ch: char, next: Option<char>) {
        if ch == '"' {
            self.quote = None;
        } else if ch == '\\' && next.is_some() {
            self.push_escaped();
        } else {
            self.parts.word.push(ch);
        }
    }

    fn redirect_in(&mut self, next: Option<char>) -> Result<(), Refused> {
        if next == Some('>') {
            return Err(Refused::Redirection);
        }

        self.parts.end_word();

        Ok(())
    }

    fn redirect_out(&mut self) -> Result<(), Refused> {
        let rest: String = self.chars.iter().skip(self.index).collect();
        let safe = SAFE_REDIRECT
            .find(&rest)
            .and_then(|found| rest.get(found.range()))
            .ok_or(Refused::FileRedirection)?;
        let parts = &mut self.parts;

        // the `2` of `2>&1` names a descriptor, not an argument
        if parts.in_word
            && parts.word.len() == 1
            && parts.word.chars().all(|digit| digit.is_ascii_digit())
        {
            parts.word.clear();
            parts.in_word = false;
        }

        parts.end_word();
        self.index = self
            .index
            .saturating_add(safe.chars().count().saturating_sub(1));

        Ok(())
    }

    fn unquoted(&mut self, ch: char, next: Option<char>) -> Result<(), Refused> {
        match ch {
            '\'' | '"' => {
                self.quote = Some(ch);
                self.parts.in_word = true;
            }
            '\\' if next.is_some() => {
                self.push_escaped();
                self.parts.in_word = true;
            }
            '<' | '>' if next == Some('(') => return Err(Refused::ProcessSubstitution),
            '<' => return self.redirect_in(next),
            '>' => return self.redirect_out(),
            ';' | '|' | '&' | '\n' => {
                self.parts.end_segment();

                if (ch == '|' || ch == '&') && next == Some(ch) {
                    self.index = self.index.saturating_add(1);
                }
            }
            _ if is_ws(ch) => self.parts.end_word(),
            _ => {
                self.parts.word.push(ch);
                self.parts.in_word = true;
            }
        }

        Ok(())
    }

    fn step(&mut self, ch: char) -> Result<(), Refused> {
        let next = self.chars.get(self.index.saturating_add(1)).copied();

        if self.quote == Some('\'') {
            if ch == '\'' {
                self.quote = None;
            } else {
                self.parts.word.push(ch);
            }

            return Ok(());
        }

        if ch == '`' || (ch == '$' && next == Some('(')) {
            return Err(Refused::CommandSubstitution);
        }

        if self.quote == Some('"') {
            self.double_quoted(ch, next);

            return Ok(());
        }

        self.unquoted(ch, next)
    }
}

/// Split `cmd` into simple commands (on `;`, `&&`, `||`, `|`, `&` and newlines), each a list of words with quotes removed.
///
/// # Errors
/// [`Refused`]: command or process substitution, an unterminated quote, and redirection that could write a file.
pub fn split_command(cmd: &str) -> Result<Vec<Vec<String>>, Refused> {
    let mut state = Splitter {
        chars: cmd.chars().collect(),
        index: 0,
        parts: Parts::default(),
        quote: None,
    };

    while let Some(&ch) = state.chars.get(state.index) {
        state.step(ch)?;
        state.index = state.index.saturating_add(1);
    }

    if state.quote.is_some() {
        return Err(Refused::UnterminatedQuote);
    }

    state.parts.end_segment();

    Ok(state.parts.segments)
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
    #[case::open_quote("echo 'x", Refused::UnterminatedQuote)]
    fn refuses(#[case] cmd: &str, #[case] want: Refused) {
        assert_eq!(split_command(cmd), Err(want));
    }
}
